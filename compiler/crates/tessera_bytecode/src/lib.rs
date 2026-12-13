//! Tessera's portable stack bytecode. The executable contains constant data,
//! struct layouts and flat instruction streams. Only builtins need a host VM.

mod compiler;
mod format;
mod machine;
mod verify;

use std::collections::HashMap;
use tessera_check::{ConstValue, HBin, HUn, Program, Type};
use tessera_vm::Vm;

/// Compile a checked Tessera program into a self-contained bytecode file.
pub fn compile(program: &Program) -> Result<Vec<u8>, String> {
    let functions = compiler::lower(program)?;
    format::encode(program, &functions)
}

/// Validate a bytecode file and run `main` with fresh globals and call frames.
pub fn execute(bytes: &[u8], vm: &mut Vm) -> Result<i64, String> {
    let module = format::decode(bytes).map_err(|e| format!("invalid Tessera bytecode: {e}"))?;
    let entry = verify::module(&module).map_err(|e| format!("invalid Tessera bytecode: {e}"))?;
    machine::run(module, entry, vm)
}

type Structs = HashMap<String, Vec<(String, Type)>>;

struct Module {
    structs: Structs,
    globals: Vec<(Type, ConstValue)>,
    functions: Vec<Function>,
}

struct Function {
    name: String,
    arity: usize,
    locals: Vec<Type>,
    code: Vec<Op>,
}

#[derive(Clone, Copy)]
enum Root {
    Local(usize),
    Global(usize),
    Temporary,
}

enum Step {
    Field(usize),
    Index,
}

/// Field offsets are resolved by the compiler. Dynamic indices are on the
/// operand stack in source order. Only the selected value is copied on a load.
struct Access {
    root: Root,
    path: Vec<Step>,
}

impl Access {
    fn new(root: Root) -> Self {
        Self {
            root,
            path: Vec::new(),
        }
    }

    fn indices(&self) -> usize {
        self.path
            .iter()
            .filter(|s| matches!(s, Step::Index))
            .count()
    }
}

enum Op {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
    Load(Access),
    Store(Access, bool), // keep a copy of the assigned value for an expression
    ZeroLocal(usize),
    Array(usize),
    Struct(String, Vec<usize>),
    Unary(HUn),
    Binary(HBin, Type),
    Cast(Type, Type),
    Pop,
    Jump(usize),
    JumpIf(bool, usize),
    Call(usize, usize),
    Builtin(String, usize),
    Return,
}

impl Op {
    /// Number of operands consumed and produced, excluding frame locals.
    fn effect(&self) -> (usize, usize) {
        match self {
            Self::Int(_) | Self::Bool(_) | Self::Float(_) | Self::Str(_) => (0, 1),
            Self::Load(a) => (
                a.indices() + usize::from(matches!(a.root, Root::Temporary)),
                1,
            ),
            Self::Store(a, keep) => (a.indices() + 1, usize::from(*keep)),
            Self::ZeroLocal(_) | Self::Jump(_) => (0, 0),
            Self::Array(n) | Self::Call(_, n) | Self::Builtin(_, n) => (*n, 1),
            Self::Struct(_, order) => (order.len(), 1),
            Self::Unary(_) | Self::Cast(_, _) => (1, 1),
            Self::Binary(_, _) => (2, 1),
            Self::Pop | Self::JumpIf(_, _) | Self::Return => (1, 0),
        }
    }
}
