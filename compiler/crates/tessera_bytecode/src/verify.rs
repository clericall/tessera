//! Verify the complete file before running any code, including host calls.

use crate::{format::MAX_DEPTH, Function, Module, Op, Root, Step, Structs};
use std::collections::HashSet;
use tessera_check::{ConstValue, Type};
use tessera_vm::Value;

// A small repeat or type descriptor can request a very large allocation. Bound
// the expanded globals and each zero initializer before invoking VM helpers.
const MAX_INITIAL_BYTES: usize = 512 * 1024 * 1024;
const VALUE_BYTES: usize = std::mem::size_of::<Value>();

fn constant_bytes(value: &ConstValue) -> usize {
    VALUE_BYTES.saturating_add(match value {
        ConstValue::Str(s) => s.len(),
        ConstValue::Array(items) => items
            .iter()
            .map(constant_bytes)
            .fold(0, usize::saturating_add),
        ConstValue::Repeat(v, n) => constant_bytes(v).saturating_mul((*n).max(1)),
        _ => 0,
    })
}

fn zero_bytes(ty: &Type, structs: &Structs, depth: usize) -> Result<usize, String> {
    if depth > MAX_DEPTH {
        return Err("recursive or deeply nested value type".into());
    }
    let mut size = VALUE_BYTES;
    match ty {
        Type::Array { elem, len } => {
            let bytes = zero_bytes(elem, structs, depth + 1)?;
            size = size.saturating_add(bytes.saturating_mul((*len).max(1)));
        }
        Type::Struct(name) => {
            size += name.len();
            for (_, ty) in structs.get(name).ok_or("unknown struct")? {
                size = size.saturating_add(zero_bytes(ty, structs, depth + 1)?);
                if size > MAX_INITIAL_BYTES {
                    break;
                }
            }
        }
        _ => {}
    }
    if size > MAX_INITIAL_BYTES {
        return Err("zero initializer too large".into());
    }
    Ok(size)
}

pub(super) fn module(m: &Module) -> Result<usize, String> {
    let mut size = 0usize;
    for (_, value) in &m.globals {
        size = size.saturating_add(constant_bytes(value));
        if size > MAX_INITIAL_BYTES {
            return Err("global initializers too large".into());
        }
    }
    let mut names = HashSet::new();
    let mut entry = None;
    for (id, f) in m.functions.iter().enumerate() {
        if !names.insert(&f.name) {
            return Err(format!("duplicate function `{}`", f.name));
        }
        if f.name == "main" {
            if f.arity != 0 {
                return Err("main must take no arguments".into());
            }
            entry = Some(id);
        }
        function(m, f).map_err(|e| format!("in `{}`: {e}", f.name))?;
    }
    entry.ok_or_else(|| "missing `main` function".into())
}

fn function(m: &Module, f: &Function) -> Result<(), String> {
    if f.arity > f.locals.len() {
        return Err("arity exceeds local count".into());
    }
    for op in &f.code {
        match op {
            Op::Jump(pc) | Op::JumpIf(_, pc) if *pc >= f.code.len() => {
                return Err("invalid branch target".into());
            }
            Op::Call(id, n) => {
                let callee = m.functions.get(*id).ok_or("invalid function index")?;
                if callee.arity != *n {
                    return Err(format!("wrong argument count for `{}`", callee.name));
                }
            }
            Op::ZeroLocal(id) => {
                let ty = f.locals.get(*id).ok_or("invalid local index")?;
                zero_bytes(ty, &m.structs, 0)?;
            }
            Op::Load(a) | Op::Store(a, _) => {
                let mut ty = match a.root {
                    Root::Local(i) => f.locals.get(i).ok_or("invalid local index")?,
                    Root::Global(i) => &m.globals.get(i).ok_or("invalid global index")?.0,
                    Root::Temporary if matches!(op, Op::Load(_)) => continue,
                    Root::Temporary => return Err("store to temporary".into()),
                };
                for (i, step) in a.path.iter().enumerate() {
                    ty = match (ty, step) {
                        (Type::Array { elem, .. }, Step::Index) => elem,
                        (Type::Struct(name), Step::Field(id)) => {
                            &m.structs
                                .get(name)
                                .and_then(|fields| fields.get(*id))
                                .ok_or("invalid field index")?
                                .1
                        }
                        (Type::Str, Step::Index)
                            if i + 1 == a.path.len() && matches!(op, Op::Load(_)) =>
                        {
                            break
                        }
                        _ => return Err("invalid access path".into()),
                    };
                }
            }
            Op::Struct(name, order) => {
                let n = m.structs.get(name).ok_or("unknown struct")?.len();
                let mut seen = HashSet::new();
                if order.len() != n || order.iter().any(|&i| i >= n || !seen.insert(i)) {
                    return Err("invalid struct field order".into());
                }
            }
            _ => {}
        }
    }

    // Propagate stack heights along both edges of conditional branches. Every
    // path into an instruction must agree, including the back edge of a loop.
    let mut heights = vec![None; f.code.len()];
    let mut work = vec![(0, 0usize)];
    while let Some((pc, depth)) = work.pop() {
        let op = f.code.get(pc).ok_or("control falls off end of function")?;
        if let Some(previous) = heights[pc] {
            if previous != depth {
                return Err(format!("inconsistent stack depth at instruction {pc}"));
            }
            continue;
        }
        heights[pc] = Some(depth);
        let (take, give) = op.effect();
        let next = depth
            .checked_sub(take)
            .ok_or_else(|| format!("stack underflow at instruction {pc}"))?
            + give;
        match op {
            Op::Return => continue,
            Op::Jump(target) => {
                work.push((*target, next));
                continue;
            }
            Op::JumpIf(_, target) => work.push((*target, next)),
            _ => {}
        }
        work.push((pc + 1, next));
    }
    Ok(())
}
