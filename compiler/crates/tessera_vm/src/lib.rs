//! Tree interpreter for Tessera's typed IR and runtime operations shared with bytecode.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use tessera_check::{
    Block, ConstValue, Expr, ExprKind, Func, HBin, HUn, Place, Program, Stmt, StmtKind, Type,
};

pub mod service;
mod service_runtime;

/// Integers store the bits of a u64 in an i64. The IR supplies signedness and width.
#[derive(Debug, Clone)]
pub enum Value {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(Vec<u8>),
    /// Tagged with the struct name so field lookups can resolve indices.
    Struct {
        name: String,
        fields: Vec<Value>,
    },
    Array(Vec<Value>),
}

impl Value {
    pub fn as_i64(&self) -> Result<i64, VmError> {
        match self {
            Value::Int(i) => Ok(*i),
            Value::Bool(b) => Ok(*b as i64),
            Value::Float(f) => Ok(*f as i64),
            _ => Err(VmError::type_error("integer", self)),
        }
    }

    pub fn as_f64(&self) -> Result<f64, VmError> {
        match self {
            Value::Float(f) => Ok(*f),
            Value::Int(i) => Ok(*i as f64),
            Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
            _ => Err(VmError::type_error("float", self)),
        }
    }

    pub fn as_bool(&self) -> Result<bool, VmError> {
        match self {
            Value::Bool(b) => Ok(*b),
            Value::Int(i) => Ok(*i != 0),
            Value::Float(f) => Ok(*f != 0.0),
            _ => Err(VmError::type_error("boolean", self)),
        }
    }

    pub fn as_bytes(&self) -> Result<&[u8], VmError> {
        match self {
            Value::Str(b) => Ok(b),
            _ => Err(VmError::type_error("string", self)),
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::Bool(_) => "bool",
            Value::Str(_) => "str",
            Value::Struct { .. } => "struct",
            Value::Array(_) => "array",
        }
    }
}

#[derive(Debug, Clone)]
pub enum Control {
    Normal(Option<Value>),
    Return(Value),
    Break,
    Continue,
}

/// Extract an expression result, propagating transfers out of the surrounding expression.
macro_rules! value {
    ($result:expr) => {
        match $result? {
            Control::Normal(v) => v.unwrap_or(Value::Int(0)),
            transfer => return Ok(transfer),
        }
    };
}

#[derive(Debug)]
pub enum VmError {
    Message(String),
    TypeError { expected: String, got: String },
    UnknownFunction(String),
    UnknownField { struct_name: String, field: String },
    IndexOutOfBounds { index: i64, len: usize },
    DivisionByZero,
    ModuloByZero,
    InvalidFileHandle(i64),
    FileError(String),
    IoError(String),
    ReturnOutsideFunction,
    BreakOutsideLoop,
    ContinueOutsideLoop,
}

impl VmError {
    fn type_error(expected: &str, got: &Value) -> Self {
        VmError::TypeError {
            expected: expected.to_string(),
            got: got.type_name().to_string(),
        }
    }

    fn message(s: impl Into<String>) -> Self {
        VmError::Message(s.into())
    }
}

impl std::fmt::Display for VmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VmError::Message(s) => write!(f, "{s}"),
            VmError::TypeError { expected, got } => {
                write!(f, "type error: expected {expected}, got {got}")
            }
            VmError::UnknownFunction(name) => write!(f, "unknown function `{name}`"),
            VmError::UnknownField { struct_name, field } => {
                write!(f, "unknown field `.{field}` on struct `{struct_name}`")
            }
            VmError::IndexOutOfBounds { index, len } => {
                write!(f, "index {index} out of bounds for length {len}")
            }
            VmError::DivisionByZero => write!(f, "division by zero"),
            VmError::ModuloByZero => write!(f, "modulo by zero"),
            VmError::InvalidFileHandle(h) => write!(f, "invalid file handle {h}"),
            VmError::FileError(s) => write!(f, "file error: {s}"),
            VmError::IoError(s) => write!(f, "IO error: {s}"),
            VmError::ReturnOutsideFunction => write!(f, "return outside function"),
            VmError::BreakOutsideLoop => write!(f, "break outside loop"),
            VmError::ContinueOutsideLoop => write!(f, "continue outside loop"),
        }
    }
}

impl std::error::Error for VmError {}

impl From<io::Error> for VmError {
    fn from(error: io::Error) -> Self {
        Self::IoError(error.to_string())
    }
}

struct Input {
    file: BufReader<File>,
    eof: bool,
}

#[derive(Default)]
pub struct Vm {
    funcs: HashMap<String, Arc<Func>>,
    structs: HashMap<String, Vec<(String, Type)>>,
    globals: HashMap<String, Value>,
    current: Option<Arc<Func>>,
    locals: Vec<Value>,
    files: HashMap<i64, Input>,
    next_handle: i64,
    args: Vec<String>,
    interactive: bool,
    stdout: Vec<u8>,
    lossy_stdout: OnceLock<String>,
}

impl Vm {
    /// Capture output for embedders and tests.
    pub fn new() -> Self {
        Self::default()
    }

    /// Write directly to the process's standard output, including while waiting for input.
    pub fn interactive() -> Self {
        Self {
            interactive: true,
            ..Self::new()
        }
    }

    /// Application arguments, excluding the executable name.
    pub fn set_args(&mut self, args: Vec<String>) {
        self.args = args;
    }

    pub fn load_program(&mut self, prog: &Program) {
        self.structs.clear();
        self.funcs.clear();
        self.globals.clear();
        self.files.clear();
        self.next_handle = 0;
        for s in &prog.structs {
            self.structs.insert(s.name.clone(), s.fields.clone());
        }
        for f in &prog.funcs {
            self.funcs.insert(f.name.clone(), Arc::new(f.clone()));
        }
        for (name, ty, init) in &prog.globals {
            self.globals.insert(name.clone(), const_value(init, ty));
        }
    }

    pub fn run_main(&mut self) -> Result<i64, VmError> {
        let main = self
            .funcs
            .get("main")
            .cloned()
            .ok_or_else(|| VmError::message("no `main` function found"))?;
        self.call_user_func(main, Vec::new())?.as_i64()
    }

    /// Decode the captured bytes together so separate `putc` calls can form UTF-8.
    pub fn stdout(&self) -> &str {
        match std::str::from_utf8(&self.stdout) {
            Ok(s) => s,
            Err(_) => self
                .lossy_stdout
                .get_or_init(|| String::from_utf8_lossy(&self.stdout).into_owned()),
        }
    }

    pub fn eval_expr(&mut self, e: &Expr) -> Result<Control, VmError> {
        let v = match &e.kind {
            ExprKind::IntLit(v) => Value::Int(*v as i64),
            ExprKind::FloatLit(v) => Value::Float(*v),
            ExprKind::BoolLit(b) => Value::Bool(*b),
            ExprKind::Str(s) => Value::Str(s.as_bytes().to_vec()),
            ExprKind::Var(id) => self.locals[*id].clone(),
            ExprKind::Global(name) => self
                .globals
                .get(name)
                .cloned()
                .ok_or_else(|| VmError::message(format!("unknown global `{name}`")))?,
            ExprKind::Binary { op, lhs, rhs } => {
                let l = value!(self.eval_expr(lhs));
                match op {
                    HBin::And if !l.as_bool()? => Value::Bool(false),
                    HBin::Or if l.as_bool()? => Value::Bool(true),
                    _ => {
                        let r = value!(self.eval_expr(rhs));
                        self.eval_binop(op, l, r, &lhs.ty)?
                    }
                }
            }
            ExprKind::Unary { op, expr } => {
                let v = value!(self.eval_expr(expr));
                self.eval_unary(op, v)?
            }
            ExprKind::Assign { place, value } => value!(self.assign(place, value, true)),
            ExprKind::Call { func, args } => {
                let mut values = Vec::with_capacity(args.len());
                for a in args {
                    values.push(value!(self.eval_expr(a)));
                }
                if let Some(v) = self.call_builtin(func, &values)? {
                    v
                } else {
                    let f = self
                        .funcs
                        .get(func)
                        .cloned()
                        .ok_or_else(|| VmError::UnknownFunction(func.clone()))?;
                    self.call_user_func(f, values)?
                }
            }
            ExprKind::Field { .. } | ExprKind::Index { .. } => value!(self.read_projection(e)),
            ExprKind::Cast { expr, ty } => {
                let v = value!(self.eval_expr(expr));
                cast_value(v, &expr.ty, ty)
            }
            ExprKind::ArrayInit(items) => {
                let mut values = Vec::with_capacity(items.len());
                for item in items {
                    values.push(value!(self.eval_expr(item)));
                }
                Value::Array(values)
            }
            ExprKind::StructInit { name, fields } => {
                let def = self
                    .structs
                    .get(name)
                    .ok_or_else(|| VmError::message(format!("unknown struct `{name}`")))?;
                let mut values = vec![Value::Int(0); def.len()];
                for (field, expr) in fields {
                    let index = field_index(&self.structs, name, field)?;
                    values[index] = value!(self.eval_expr(expr));
                }
                Value::Struct {
                    name: name.clone(),
                    fields: values,
                }
            }
            ExprKind::If { cond, then, els } => {
                if value!(self.eval_expr(cond)).as_bool()? {
                    value!(self.eval_block(then))
                } else if let Some(block) = els {
                    value!(self.eval_block(block))
                } else {
                    Value::Int(0)
                }
            }
            ExprKind::While { cond, body } => {
                while value!(self.eval_expr(cond)).as_bool()? {
                    match self.eval_block(body)? {
                        Control::Normal(_) | Control::Continue => {}
                        Control::Break => break,
                        ret @ Control::Return(_) => return Ok(ret),
                    }
                }
                Value::Int(0)
            }
            ExprKind::Loop(body) => {
                loop {
                    match self.eval_block(body)? {
                        Control::Normal(_) | Control::Continue => {}
                        Control::Break => break,
                        ret @ Control::Return(_) => return Ok(ret),
                    }
                }
                Value::Int(0)
            }
            ExprKind::For { id, lo, hi, body } => {
                let start = value!(self.eval_expr(lo)).as_i64()?;
                let end = value!(self.eval_expr(hi)).as_i64()?;
                for i in start..end {
                    self.locals[*id] = Value::Int(i);
                    match self.eval_block(body)? {
                        Control::Normal(_) | Control::Continue => {}
                        Control::Break => break,
                        ret @ Control::Return(_) => return Ok(ret),
                    }
                }
                Value::Int(0)
            }
            ExprKind::Block(block) => value!(self.eval_block(block)),
            ExprKind::Unit => Value::Int(0),
        };
        Ok(Control::Normal(Some(normalize(v, &e.ty))))
    }

    fn eval_block(&mut self, block: &Block) -> Result<Control, VmError> {
        for stmt in &block.stmts {
            match self.eval_stmt(stmt)? {
                Control::Normal(_) => {}
                transfer => return Ok(transfer),
            }
        }
        match &block.tail {
            Some(e) => self.eval_expr(e),
            None => Ok(Control::Normal(None)),
        }
    }

    fn eval_stmt(&mut self, stmt: &Stmt) -> Result<Control, VmError> {
        match &stmt.kind {
            StmtKind::Let { id, init } => {
                self.locals[*id] = match init {
                    Some(e) => value!(self.eval_expr(e)),
                    None => {
                        let f = self
                            .current
                            .as_ref()
                            .ok_or(VmError::ReturnOutsideFunction)?;
                        zero_value(&f.local_tys[*id], &self.structs)
                    }
                };
                Ok(Control::Normal(None))
            }
            StmtKind::Expr(e) => match &e.kind {
                ExprKind::Assign { place, value } => self.assign(place, value, false),
                _ => self.eval_expr(e),
            },
            StmtKind::Return(e) => Ok(Control::Return(match e {
                Some(e) => value!(self.eval_expr(e)),
                None => Value::Int(0),
            })),
            StmtKind::Break => Ok(Control::Break),
            StmtKind::Continue => Ok(Control::Continue),
        }
    }

    fn call_user_func(&mut self, f: Arc<Func>, mut args: Vec<Value>) -> Result<Value, VmError> {
        if args.len() != f.arity {
            return Err(VmError::message(format!(
                "function `{}` expects {} argument(s), found {}",
                f.name,
                f.arity,
                args.len()
            )));
        }
        // Let initializes each slot when reached. Reuse the argument allocation and
        // share the immutable body across calls, including recursive calls.
        args.resize(f.local_tys.len(), Value::Int(0));
        let saved_locals = std::mem::replace(&mut self.locals, args);
        let saved_func = self.current.replace(Arc::clone(&f));
        let result = self.eval_block(&f.body);
        self.current = saved_func;
        self.locals = saved_locals;
        match result? {
            Control::Normal(Some(v)) | Control::Return(v) => Ok(normalize(v, &f.ret)),
            Control::Normal(None) => Ok(Value::Int(0)),
            Control::Break => Err(VmError::BreakOutsideLoop),
            Control::Continue => Err(VmError::ContinueOutsideLoop),
        }
    }

    /// `operand_type` is the type of the operands, including for comparisons.
    /// The caller short-circuits logical operators before evaluating the RHS.
    pub fn eval_binop(
        &self,
        op: &HBin,
        l: Value,
        r: Value,
        operand_type: &Type,
    ) -> Result<Value, VmError> {
        use HBin::*;
        match (l, r, operand_type) {
            (Value::Int(a), Value::Int(b), Type::Int { bits, signed }) => {
                // Perform the operation in the actual integer type. This also masks
                // shift counts to the width and wraps MIN / -1 at every width.
                macro_rules! integer_op {
                    ($ty:ty) => {{
                        let (a, b) = (a as $ty, b as $ty);
                        let n = match op {
                            Add => a.wrapping_add(b),
                            Sub => a.wrapping_sub(b),
                            Mul => a.wrapping_mul(b),
                            Div if b == 0 => return Err(VmError::DivisionByZero),
                            Div => a.wrapping_div(b),
                            Rem if b == 0 => return Err(VmError::ModuloByZero),
                            Rem => a.wrapping_rem(b),
                            Shl => a.wrapping_shl(b as u32),
                            Shr => a.wrapping_shr(b as u32),
                            BitAnd => a & b,
                            BitOr => a | b,
                            BitXor => a ^ b,
                            _ => return compare(op, a, b),
                        };
                        Ok(Value::Int(n as i64))
                    }};
                }
                match (bits, signed) {
                    (8, true) => integer_op!(i8),
                    (8, false) => integer_op!(u8),
                    (16, true) => integer_op!(i16),
                    (16, false) => integer_op!(u16),
                    (32, true) => integer_op!(i32),
                    (32, false) => integer_op!(u32),
                    (64, true) => integer_op!(i64),
                    (64, false) => integer_op!(u64),
                    _ => Err(VmError::message("unsupported integer width")),
                }
            }
            (Value::Float(a), Value::Float(b), Type::F32 | Type::F64) => {
                macro_rules! float_op {
                    ($ty:ty) => {{
                        let (a, b) = (a as $ty, b as $ty);
                        let n = match op {
                            Add => a + b,
                            Sub => a - b,
                            Mul => a * b,
                            Div => a / b,
                            _ => return compare(op, a, b),
                        };
                        Ok(Value::Float(n as f64))
                    }};
                }
                if *operand_type == Type::F32 {
                    float_op!(f32)
                } else {
                    float_op!(f64)
                }
            }
            (Value::Bool(a), Value::Bool(b), Type::Bool) => match op {
                And => Ok(Value::Bool(a && b)),
                Or => Ok(Value::Bool(a || b)),
                _ => compare(op, a, b),
            },
            (Value::Str(a), Value::Str(b), Type::Str) => compare(op, a, b),
            _ => Err(VmError::message(format!("invalid operands for {op:?}"))),
        }
    }

    /// Unary operations work on the full representation. Narrow the result to
    /// the expression's type with `cast_value` for smaller integer widths.
    pub fn eval_unary(&self, op: &HUn, v: Value) -> Result<Value, VmError> {
        match op {
            HUn::Neg => match v {
                Value::Int(i) => Ok(Value::Int(i.wrapping_neg())),
                Value::Float(f) => Ok(Value::Float(-f)),
                _ => Err(VmError::type_error("numeric", &v)),
            },
            HUn::Not => Ok(Value::Bool(!v.as_bool()?)),
            HUn::BitNot => Ok(Value::Int(!v.as_i64()?)),
        }
    }
}

// A chain such as rows[i].cells[j].count is collected from the outside in.
// Evaluate its indices in source order before borrowing the underlying storage.
enum Projection<'a> {
    Field(&'a str),
    Index(&'a Expr, i64),
}

fn field_index(
    structs: &HashMap<String, Vec<(String, Type)>>,
    name: &str,
    field: &str,
) -> Result<usize, VmError> {
    structs
        .get(name)
        .and_then(|fields| fields.iter().position(|(n, _)| n == field))
        .ok_or_else(|| VmError::UnknownField {
            struct_name: name.into(),
            field: field.into(),
        })
}

fn checked_index(index: i64, len: usize) -> Result<usize, VmError> {
    usize::try_from(index)
        .ok()
        .filter(|i| *i < len)
        .ok_or(VmError::IndexOutOfBounds { index, len })
}

impl Projection<'_> {
    fn select<'a>(
        &self,
        base: &'a mut Value,
        structs: &HashMap<String, Vec<(String, Type)>>,
    ) -> Result<&'a mut Value, VmError> {
        match (self, base) {
            (Self::Field(field), Value::Struct { name, fields }) => {
                let i = field_index(structs, name, field)?;
                Ok(&mut fields[i])
            }
            (Self::Index(_, index), Value::Array(items)) => {
                let i = checked_index(*index, items.len())?;
                Ok(&mut items[i])
            }
            (Self::Field(_), other) => Err(VmError::type_error("struct", other)),
            (Self::Index(..), other) => Err(VmError::type_error("array", other)),
        }
    }
}

impl Vm {
    fn eval_indices(&mut self, path: &mut [Projection<'_>]) -> Result<Option<Control>, VmError> {
        for step in path.iter_mut().rev() {
            if let Projection::Index(expr, index) = step {
                match self.eval_expr(expr)? {
                    Control::Normal(Some(v)) => *index = v.as_i64()?,
                    Control::Normal(None) => return Err(VmError::message("index has no value")),
                    transfer => return Ok(Some(transfer)),
                }
            }
        }
        Ok(None)
    }

    fn read_projection(&mut self, mut base: &Expr) -> Result<Control, VmError> {
        let mut path = Vec::new();
        loop {
            match &base.kind {
                ExprKind::Field { base: inner, name } => {
                    path.push(Projection::Field(name));
                    base = inner;
                }
                ExprKind::Index { base: inner, index } => {
                    path.push(Projection::Index(index, 0));
                    base = inner;
                }
                _ => break,
            }
        }
        let mut temp = match &base.kind {
            ExprKind::Var(_) | ExprKind::Global(_) => None,
            _ => Some(value!(self.eval_expr(base))),
        };
        if let Some(transfer) = self.eval_indices(&mut path)? {
            return Ok(transfer);
        }
        let mut slot = match &base.kind {
            ExprKind::Var(id) => &mut self.locals[*id],
            ExprKind::Global(name) => self
                .globals
                .get_mut(name)
                .ok_or_else(|| VmError::message(format!("unknown global `{name}`")))?,
            _ => temp.as_mut().unwrap(),
        };
        for step in path.iter().rev() {
            if let (Projection::Index(_, index), Value::Str(s)) = (step, &*slot) {
                let i = checked_index(*index, s.len())?;
                return Ok(Control::Normal(Some(Value::Int(s[i] as i64))));
            }
            slot = step.select(slot, &self.structs)?;
        }
        // Only the projected value is copied, even for very large static tables.
        Ok(Control::Normal(Some(slot.clone())))
    }

    fn place_mut(&mut self, root: &Place, path: &[Projection<'_>]) -> Result<&mut Value, VmError> {
        let mut slot = match root {
            Place::Var(id) => &mut self.locals[*id],
            Place::Global(name) => self
                .globals
                .get_mut(name)
                .ok_or_else(|| VmError::message(format!("unknown global `{name}`")))?,
            _ => unreachable!("expected a local or global root"),
        };
        for step in path.iter().rev() {
            slot = step.select(slot, &self.structs)?;
        }
        Ok(slot)
    }

    fn assign(&mut self, mut root: &Place, value: &Expr, used: bool) -> Result<Control, VmError> {
        let mut path = Vec::new();
        loop {
            match root {
                Place::Field(inner, name) => {
                    path.push(Projection::Field(name));
                    root = inner;
                }
                Place::Index(inner, index) => {
                    path.push(Projection::Index(index, 0));
                    root = inner;
                }
                _ => break,
            }
        }
        if let Some(transfer) = self.eval_indices(&mut path)? {
            return Ok(transfer);
        }
        // Compound assignments use checker-generated locals for shared indices.
        let v = value!(self.eval_expr(value));
        let result = used.then(|| v.clone());
        *self.place_mut(root, &path)? = v;
        Ok(Control::Normal(result))
    }
}

fn compare<T: PartialOrd>(op: &HBin, a: T, b: T) -> Result<Value, VmError> {
    Ok(Value::Bool(match op {
        HBin::Eq => a == b,
        HBin::Ne => a != b,
        HBin::Lt => a < b,
        HBin::Le => a <= b,
        HBin::Gt => a > b,
        HBin::Ge => a >= b,
        _ => return Err(VmError::message(format!("invalid comparison {op:?}"))),
    }))
}

/// Zero-initialize a typed local, including fields and nested arrays.
pub fn zero_value(ty: &Type, structs: &HashMap<String, Vec<(String, Type)>>) -> Value {
    match ty {
        Type::Int { .. } | Type::Unit => Value::Int(0),
        Type::F32 | Type::F64 => Value::Float(0.0),
        Type::Bool => Value::Bool(false),
        Type::Str => Value::Str(Vec::new()),
        Type::Array { len: 0, .. } => Value::Array(Vec::new()),
        Type::Array { elem, len } => Value::Array(vec![zero_value(elem, structs); *len]),
        Type::Struct(name) => Value::Struct {
            name: name.clone(),
            fields: structs
                .get(name)
                .into_iter()
                .flatten()
                .map(|(_, ty)| zero_value(ty, structs))
                .collect(),
        },
    }
}

/// Materialize a checked initializer. Repetition evaluates the element once.
pub fn const_value(v: &ConstValue, ty: &Type) -> Value {
    match (v, ty) {
        (ConstValue::Int(i), _) => normalize(Value::Int(*i as i64), ty),
        (ConstValue::Float(f), _) => normalize(Value::Float(*f), ty),
        (ConstValue::Bool(b), _) => Value::Bool(*b),
        (ConstValue::Str(s), _) => Value::Str(s.as_bytes().to_vec()),
        (ConstValue::Array(items), Type::Array { elem, .. }) => {
            Value::Array(items.iter().map(|item| const_value(item, elem)).collect())
        }
        (ConstValue::Repeat(_, 0), _) => Value::Array(Vec::new()),
        (ConstValue::Repeat(item, n), Type::Array { elem, .. }) => {
            Value::Array(vec![const_value(item, elem); *n])
        }
        _ => unreachable!("array initializer requires an array type"),
    }
}

fn normalize(v: Value, ty: &Type) -> Value {
    match (v, ty) {
        (_, Type::Unit) => Value::Int(0),
        (Value::Int(i), Type::Int { bits, signed }) => Value::Int(match (bits, signed) {
            (8, true) => i as i8 as i64,
            (8, false) => i as u8 as i64,
            (16, true) => i as i16 as i64,
            (16, false) => i as u16 as i64,
            (32, true) => i as i32 as i64,
            (32, false) => i as u32 as i64,
            _ => i,
        }),
        (Value::Float(f), Type::F32) => Value::Float(f as f32 as f64),
        (v, _) => v,
    }
}

/// Cast using the source signedness and target width, including full-range u64.
pub fn cast_value(v: Value, source: &Type, target: &Type) -> Value {
    let unsigned = matches!(source, Type::Int { signed: false, .. });
    match (normalize(v, source), target) {
        (Value::Int(i), Type::F32) if unsigned => Value::Float(i as u64 as f32 as f64),
        (Value::Int(i), Type::F32) => Value::Float(i as f32 as f64),
        (Value::Int(i), Type::F64) if unsigned => Value::Float(i as u64 as f64),
        (Value::Int(i), Type::F64) => Value::Float(i as f64),
        (Value::Float(f), Type::Int { bits, signed }) => Value::Int(match (bits, signed) {
            (8, true) => f as i8 as i64,
            (8, false) => f as u8 as i64,
            (16, true) => f as i16 as i64,
            (16, false) => f as u16 as i64,
            (32, true) => f as i32 as i64,
            (32, false) => f as u32 as i64,
            (64, false) => f as u64 as i64,
            _ => f as i64,
        }),
        (Value::Int(i), Type::Bool) => Value::Bool(i != 0),
        (Value::Float(f), Type::Bool) => Value::Bool(f != 0.0),
        (Value::Bool(b), Type::Int { .. }) => Value::Int(b as i64),
        (Value::Bool(b), Type::F32 | Type::F64) => Value::Float(b as u8 as f64),
        (v, _) => normalize(v, target),
    }
}

impl Vm {
    fn write_output(&mut self, bytes: &[u8]) -> Result<(), VmError> {
        if self.interactive {
            io::stdout().write_all(bytes)?;
        } else {
            self.lossy_stdout.take();
            self.stdout.extend_from_slice(bytes);
        }
        Ok(())
    }

    fn flush(&self) -> Result<(), VmError> {
        if self.interactive {
            io::stdout().flush()?;
        }
        Ok(())
    }

    fn read_file<const N: usize>(&mut self, handle: i64) -> Option<[u8; N]> {
        let input = self.files.get_mut(&handle)?;
        let mut bytes = [0; N];
        if input.file.read_exact(&mut bytes).is_err() {
            input.eof = true;
            return None;
        }
        Some(bytes)
    }

    /// Dispatch a runtime builtin, returning `None` for user-defined functions.
    pub fn call_builtin(&mut self, name: &str, args: &[Value]) -> Result<Option<Value>, VmError> {
        use Value::{Bool, Int, Str};
        let result = match (name, args) {
            (
                "print_i64" | "print_uint" | "print_bool" | "print_str" | "putstr" | "putc"
                | "putint",
                [v],
            ) => {
                match name {
                    "print_uint" => {
                        self.write_output((v.as_i64()? as u64).to_string().as_bytes())?
                    }
                    "print_i64" | "putint" => {
                        self.write_output(v.as_i64()?.to_string().as_bytes())?
                    }
                    "print_bool" => {
                        self.write_output(if v.as_bool()? { b"true" } else { b"false" })?
                    }
                    "putc" => self.write_output(&[v.as_i64()? as u8])?,
                    _ => self.write_output(v.as_bytes()?)?,
                }
                if name.starts_with("print_") {
                    self.write_output(b"\n")?;
                }
                Int(0)
            }
            ("flush", []) => {
                self.flush()?;
                Int(0)
            }
            ("read_line", []) => {
                self.flush()?;
                let mut bytes = Vec::new();
                io::stdin().lock().read_until(b'\n', &mut bytes)?;
                if bytes.last() == Some(&b'\n') {
                    bytes.pop();
                }
                if bytes.last() == Some(&b'\r') {
                    bytes.pop();
                }
                Str(bytes)
            }
            ("argc", []) => Int(self.args.len() as i64),
            ("arg", [index]) => {
                let s = usize::try_from(index.as_i64()?)
                    .ok()
                    .and_then(|i| self.args.get(i));
                Str(s.map_or_else(Vec::new, |s| s.as_bytes().to_vec()))
            }
            ("now_ms", []) => Int(SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64),
            ("fopen", [path]) => {
                let file = std::str::from_utf8(path.as_bytes()?)
                    .ok()
                    .and_then(|path| File::open(path).ok());
                if let Some(file) = file {
                    self.next_handle += 1;
                    self.files.insert(
                        self.next_handle,
                        Input {
                            file: BufReader::new(file),
                            eof: false,
                        },
                    );
                    Int(self.next_handle)
                } else {
                    Int(-1)
                }
            }
            ("fread_u8", [h]) => Int(self.read_file(h.as_i64()?).map_or(-1, |[b]| b as i64)),
            ("fread_i16", [h]) => Int(self
                .read_file(h.as_i64()?)
                .map_or(-1, |b| i16::from_le_bytes(b) as i64)),
            ("fread_i32", [h]) => Int(self
                .read_file(h.as_i64()?)
                .map_or(-1, |b| i32::from_le_bytes(b) as i64)),
            ("feof", [h]) => Bool(self.files.get(&h.as_i64()?).is_none_or(|input| input.eof)),
            ("fclose", [h]) => Int(if self.files.remove(&h.as_i64()?).is_some() {
                0
            } else {
                -1
            }),
            ("fsize", [h]) => Int(self
                .files
                .get(&h.as_i64()?)
                .and_then(|input| input.file.get_ref().metadata().ok())
                .and_then(|meta| i64::try_from(meta.len()).ok())
                .unwrap_or(-1)),
            ("fseek", [h, offset]) => {
                let offset = offset.as_i64()?;
                let Some(input) = self.files.get_mut(&h.as_i64()?) else {
                    return Ok(Some(Int(-1)));
                };
                if offset < 0 || input.file.seek(SeekFrom::Start(offset as u64)).is_err() {
                    Int(-1)
                } else {
                    input.eof = false;
                    Int(0)
                }
            }
            ("len", [s]) => Int(s.as_bytes()?.len() as i64),
            ("concat", [a, b]) => Str([a.as_bytes()?, b.as_bytes()?].concat()),
            ("substr", [s, from, len]) => {
                let bytes = s.as_bytes()?;
                let from = from.as_i64()?.clamp(0, bytes.len() as i64) as usize;
                let len = len.as_i64()?.clamp(0, (bytes.len() - from) as i64) as usize;
                Str(bytes[from..from + len].to_vec())
            }
            ("popcount", [a]) => Int(a.as_i64()?.count_ones() as i64),
            ("ctz", [a]) => Int(a.as_i64()?.trailing_zeros() as i64),
            ("clz", [a]) => Int(a.as_i64()?.leading_zeros() as i64),
            ("pext", [x, mask]) | ("btable_index", [x, mask, _]) => {
                Int(pext(x.as_i64()? as u64, mask.as_i64()? as u64) as i64)
            }
            ("pdep", [x, mask]) => Int(pdep(x.as_i64()? as u64, mask.as_i64()? as u64) as i64),
            ("rotl", [x, n]) => Int(x.as_i64()?.rotate_left(n.as_i64()? as u32)),
            ("rotr", [x, n]) => Int(x.as_i64()?.rotate_right(n.as_i64()? as u32)),
            ("clmul", [x, y]) => {
                let (x, mut y) = (x.as_i64()? as u64, y.as_i64()? as u64);
                let mut result = 0;
                while y != 0 {
                    result ^= x << y.trailing_zeros();
                    y &= y - 1;
                }
                Int(result as i64)
            }
            _ => return service::call_builtin(name, args),
        };
        Ok(Some(result))
    }
}

fn pext(x: u64, mut mask: u64) -> u64 {
    let mut result = 0;
    let mut bit = 1;
    while mask != 0 {
        if x & (mask & mask.wrapping_neg()) != 0 {
            result |= bit;
        }
        mask &= mask - 1;
        bit <<= 1;
    }
    result
}

fn pdep(mut x: u64, mut mask: u64) -> u64 {
    let mut result = 0;
    while mask != 0 {
        if x & 1 != 0 {
            result |= mask & mask.wrapping_neg();
        }
        mask &= mask - 1;
        x >>= 1;
    }
    result
}
