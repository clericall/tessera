use crate::{Access, Module, Op, Root, Step};
use tessera_vm::{cast_value, const_value, zero_value, Value, Vm, VmError};

/// Arguments already occupy the first local slots at `base`. Keeping locals
/// and operands in one vector lets a call transfer even aggregate arguments
/// without another copy. A return drops the whole callee segment at once.
struct Frame {
    function: usize,
    pc: usize,
    base: usize,
}

const MAX_FRAMES: usize = 65_536;
const MAX_STACK_SLOTS: usize = 8 * 1024 * 1024;

pub(super) fn run(module: Module, entry: usize, vm: &mut Vm) -> Result<i64, String> {
    execute(module, entry, vm).map_err(|e| e.to_string())
}

fn pop(stack: &mut Vec<Value>) -> Result<Value, VmError> {
    stack
        .pop()
        .ok_or_else(|| VmError::Message("operand stack underflow".into()))
}

fn execute(module: Module, entry: usize, vm: &mut Vm) -> Result<i64, VmError> {
    let Module {
        functions,
        structs,
        globals,
    } = module;
    let mut globals: Vec<Value> = globals
        .into_iter()
        .map(|(ty, v)| const_value(&v, &ty))
        .collect();
    let mut stack = vec![Value::Int(0); functions[entry].locals.len()];
    let mut callers = Vec::new();
    let mut frame = Frame {
        function: entry,
        pc: 0,
        base: 0,
    };

    loop {
        // The verifier checks function and local indices, control flow and
        // operand heights. Data-dependent array and byte indices are checked here.
        let f = &functions[frame.function];
        let op = &f.code[frame.pc];
        frame.pc += 1;
        match op {
            Op::Int(i) => stack.push(Value::Int(*i)),
            Op::Float(v) => stack.push(Value::Float(*v)),
            Op::Bool(b) => stack.push(Value::Bool(*b)),
            Op::Str(s) => stack.push(Value::Str(s.as_bytes().to_vec())),
            Op::Pop => {
                pop(&mut stack)?;
            }
            Op::ZeroLocal(i) => stack[frame.base + i] = zero_value(&f.locals[*i], &structs),
            Op::Load(a) => {
                let start = stack.len() - a.indices();
                let value = match select(a, &mut stack, start, frame.base, &mut globals)? {
                    Selected::Slot(v) => v.clone(),
                    Selected::Byte(b) => Value::Int(i64::from(b)),
                };
                stack.truncate(start - usize::from(matches!(a.root, Root::Temporary)));
                stack.push(value);
            }
            Op::Store(a, keep) => {
                let value = pop(&mut stack)?;
                let result = keep.then(|| value.clone());
                let start = stack.len() - a.indices();
                match select(a, &mut stack, start, frame.base, &mut globals)? {
                    Selected::Slot(slot) => *slot = value,
                    Selected::Byte(_) => {
                        return Err(VmError::Message("cannot write a string byte".into()))
                    }
                }
                stack.truncate(start);
                if let Some(value) = result {
                    stack.push(value);
                }
            }
            Op::Array(n) => {
                let items = stack.split_off(stack.len() - n);
                stack.push(Value::Array(items));
            }
            Op::Struct(name, order) => {
                let mut fields = vec![Value::Int(0); order.len()];
                for &i in order.iter().rev() {
                    fields[i] = pop(&mut stack)?;
                }
                stack.push(Value::Struct {
                    name: name.clone(),
                    fields,
                });
            }
            Op::Unary(op) => {
                let value = pop(&mut stack)?;
                stack.push(vm.eval_unary(op, value)?);
            }
            Op::Binary(op, ty) => {
                let right = pop(&mut stack)?;
                let left = pop(&mut stack)?;
                stack.push(vm.eval_binop(op, left, right, ty)?);
            }
            Op::Cast(source, target) => {
                let value = pop(&mut stack)?;
                stack.push(cast_value(value, source, target));
            }
            Op::Jump(pc) => frame.pc = *pc,
            Op::JumpIf(test, pc) => {
                if pop(&mut stack)?.as_bool()? == *test {
                    frame.pc = *pc;
                }
            }
            Op::Builtin(name, argc) => {
                let base = stack.len() - argc;
                let value = vm
                    .call_builtin(name, &stack[base..])?
                    .ok_or_else(|| VmError::UnknownFunction(name.clone()))?;
                stack.truncate(base);
                stack.push(value);
            }
            Op::Call(id, argc) => {
                let base = stack.len() - argc;
                let size = base + functions[*id].locals.len();
                if callers.len() + 1 >= MAX_FRAMES || size > MAX_STACK_SLOTS {
                    return Err(VmError::Message("bytecode stack limit exceeded".into()));
                }
                stack.resize(size, Value::Int(0));
                callers.push(frame);
                frame = Frame {
                    function: *id,
                    pc: 0,
                    base,
                };
            }
            Op::Return => {
                let result = pop(&mut stack)?;
                let Some(caller) = callers.pop() else {
                    return result.as_i64();
                };
                stack.truncate(frame.base);
                stack.push(result);
                frame = caller;
            }
        }
    }
}

enum Selected<'a> {
    Slot(&'a mut Value),
    Byte(u8),
}

fn index(v: &Value, len: usize) -> Result<usize, VmError> {
    let index = v.as_i64()?;
    usize::try_from(index)
        .ok()
        .filter(|&i| i < len)
        .ok_or(VmError::IndexOutOfBounds { index, len })
}

fn select<'a>(
    access: &Access,
    stack: &'a mut [Value],
    start: usize,
    base: usize,
    globals: &'a mut [Value],
) -> Result<Selected<'a>, VmError> {
    let (values, indices) = stack.split_at_mut(start);
    let mut slot = match access.root {
        Root::Local(i) => &mut values[base + i],
        Root::Global(i) => &mut globals[i],
        Root::Temporary => &mut values[start - 1],
    };
    let mut ix = 0;
    for (i, step) in access.path.iter().enumerate() {
        slot = match (slot, step) {
            (Value::Struct { fields, .. }, Step::Field(id)) => fields
                .get_mut(*id)
                .ok_or_else(|| VmError::Message("invalid field index".into()))?,
            (Value::Array(items), Step::Index) => {
                let j = index(&indices[ix], items.len())?;
                ix += 1;
                &mut items[j]
            }
            (Value::Str(bytes), Step::Index) if i + 1 == access.path.len() => {
                return Ok(Selected::Byte(bytes[index(&indices[ix], bytes.len())?]));
            }
            _ => return Err(VmError::Message("invalid field or index operation".into())),
        };
    }
    Ok(Selected::Slot(slot))
}
