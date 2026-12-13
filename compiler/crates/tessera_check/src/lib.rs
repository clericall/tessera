//! Tessera type checker and typed IR shared by all execution backends.

use std::collections::{HashMap, HashSet};

use tessera_ast as a;
use tessera_lexer::Span;

mod const_eval;
pub use const_eval::ConstValue;

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Type {
    Int { bits: u16, signed: bool },
    F32,
    F64,
    Bool,
    Unit,
    Array { elem: Box<Type>, len: usize },
    Struct(String),
    Str,
}

impl Type {
    pub fn i64() -> Type {
        Type::Int {
            bits: 64,
            signed: true,
        }
    }
    pub fn u64() -> Type {
        Type::Int {
            bits: 64,
            signed: false,
        }
    }
    pub fn i32() -> Type {
        Type::Int {
            bits: 32,
            signed: true,
        }
    }
    pub fn is_int(&self) -> bool {
        matches!(self, Type::Int { .. })
    }
    pub fn is_bool(&self) -> bool {
        matches!(self, Type::Bool)
    }
    pub fn is_float(&self) -> bool {
        matches!(self, Type::F32 | Type::F64)
    }

    pub fn is_numeric(&self) -> bool {
        self.is_int() || self.is_float()
    }
    pub fn display(&self) -> String {
        match self {
            Type::Int { bits, signed } => format!("{}{}", if *signed { "i" } else { "u" }, bits),
            Type::F32 => "f32".into(),
            Type::F64 => "f64".into(),
            Type::Bool => "bool".into(),
            Type::Str => "str".into(),
            Type::Unit => "()".into(),
            Type::Array { elem, len } => format!("[{}; {}]", elem.display(), len),
            Type::Struct(n) => n.clone(),
        }
    }
}

fn unify_int(x: &Type, y: &Type) -> Option<Type> {
    match (x, y) {
        (
            Type::Int {
                bits: b1,
                signed: s1,
            },
            Type::Int {
                bits: b2,
                signed: s2,
            },
        ) => Some(Type::Int {
            bits: (*b1).max(*b2),
            signed: *s1 && *s2,
        }),
        _ => None,
    }
}

fn unify_float(x: &Type, y: &Type) -> Option<Type> {
    match (x, y) {
        (Type::F32, Type::F32) => Some(Type::F32),
        (Type::F32, Type::F64) | (Type::F64, Type::F32) | (Type::F64, Type::F64) => Some(Type::F64),
        _ => None,
    }
}

fn builtin_type(name: &str) -> Option<Type> {
    Some(match name {
        "i8" => Type::Int {
            bits: 8,
            signed: true,
        },
        "i16" => Type::Int {
            bits: 16,
            signed: true,
        },
        "i32" => Type::Int {
            bits: 32,
            signed: true,
        },
        "i64" | "isize" => Type::Int {
            bits: 64,
            signed: true,
        },
        "u8" => Type::Int {
            bits: 8,
            signed: false,
        },
        "u16" => Type::Int {
            bits: 16,
            signed: false,
        },
        "u32" => Type::Int {
            bits: 32,
            signed: false,
        },
        "u64" | "usize" => Type::Int {
            bits: 64,
            signed: false,
        },
        "bool" => Type::Bool,
        "str" => Type::Str,
        "f32" => Type::F32,
        "f64" => Type::F64,
        _ => return None,
    })
}

type Signature = (Vec<Type>, Type);

fn builtin_signature(name: &str) -> Option<Signature> {
    use Type::{Bool, Str, Unit};
    let i = Type::i64;
    let u = Type::u64;
    Some(match name {
        "popcount" | "ctz" | "clz" => (vec![u()], Type::i32()),
        "pext" | "pdep" | "rotl" | "rotr" | "clmul" => (vec![u(), u()], u()),
        "btable_index" => (vec![u(), u(), i()], i()),
        "print_i64" | "putint" | "putc" => (vec![i()], Unit),
        "print_uint" => (vec![u()], Unit),
        "print_bool" => (vec![Bool], Unit),
        "print_str" | "putstr" => (vec![Str], Unit),
        "flush" => (vec![], Unit),
        "read_line" => (vec![], Str),
        "now_ms" | "argc" => (vec![], i()),
        "len" | "fopen" | "http_listen" => (vec![Str], i()),
        "substr" => (vec![Str, i(), i()], Str),
        "concat" => (vec![Str, Str], Str),
        "str_eq" => (vec![Str, Str], Bool),
        "json_quote" | "read_text" => (vec![Str], Str),
        "write_text" => (vec![Str, Str], i()),
        "fread_u8" | "fread_i16" | "fread_i32" | "fclose" | "fsize" | "http_accept"
        | "http_close" => (vec![i()], i()),
        "feof" => (vec![i()], Bool),
        "fseek" => (vec![i(), i()], i()),
        "arg" | "int_str" | "http_addr" | "http_method" | "http_path" | "http_body" => {
            (vec![i()], Str)
        }
        "http_reply" => (vec![i(), i(), Str, Str], i()),
        _ => return None,
    })
}

fn parse_int_lit(s: &str) -> Option<i128> {
    let s: String = s.chars().filter(|&c| c != '_').collect();
    let (radix, digits) = if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        (16, h)
    } else if let Some(b) = s.strip_prefix("0b").or_else(|| s.strip_prefix("0B")) {
        (2, b)
    } else {
        (10, s.as_str())
    };
    i128::from_str_radix(digits, radix).ok()
}

fn decode_str(raw: &str) -> String {
    let b = raw.as_bytes();
    if b.len() < 2 {
        return String::new();
    }
    let inner = &raw[1..raw.len() - 1];
    let mut out = String::new();
    let mut it = inner.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('0') => out.push('\0'),
                Some(o) => out.push(o),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Typed IR (TIR)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct StructDef {
    pub name: String,
    pub fields: Vec<(String, Type)>,
}

#[derive(Debug, Clone)]
pub struct Program {
    pub funcs: Vec<Func>,
    pub structs: Vec<StructDef>,
    pub globals: Vec<(String, Type, ConstValue)>,
}

#[derive(Debug, Clone)]
pub struct Func {
    pub name: String,
    pub ret: Type,
    pub arity: usize,
    pub local_tys: Vec<Type>,
    pub body: Block,
}

#[derive(Debug, Clone)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub tail: Option<Box<Expr>>,
}

#[derive(Debug, Clone)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum StmtKind {
    Let { id: usize, init: Option<Expr> },
    Expr(Expr),
    Return(Option<Expr>),
    Break,
    Continue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HBin {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Shl,
    Shr,
    BitAnd,
    BitOr,
    BitXor,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}
impl HBin {
    pub fn symbol(&self) -> &'static str {
        match self {
            HBin::Add => "+",
            HBin::Sub => "-",
            HBin::Mul => "*",
            HBin::Div => "/",
            HBin::Rem => "%",
            HBin::Shl => "<<",
            HBin::Shr => ">>",
            HBin::BitAnd => "&",
            HBin::BitOr => "|",
            HBin::BitXor => "^",
            HBin::Eq => "==",
            HBin::Ne => "!=",
            HBin::Lt => "<",
            HBin::Le => "<=",
            HBin::Gt => ">",
            HBin::Ge => ">=",
            HBin::And => "&&",
            HBin::Or => "||",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HUn {
    Neg,
    Not,
    BitNot,
}

/// An assignable location.
#[derive(Debug, Clone)]
pub enum Place {
    Var(usize),
    Global(String),
    Field(Box<Place>, String),
    Index(Box<Place>, Box<Expr>),
}

#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub ty: Type,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    IntLit(i128),
    FloatLit(f64),
    BoolLit(bool),
    Str(String),
    Var(usize),
    Binary {
        op: HBin,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    Unary {
        op: HUn,
        expr: Box<Expr>,
    },
    Assign {
        place: Box<Place>,
        value: Box<Expr>,
    },
    Call {
        func: String,
        args: Vec<Expr>,
    },
    Field {
        base: Box<Expr>,
        name: String,
    },
    Index {
        base: Box<Expr>,
        index: Box<Expr>,
    },
    Cast {
        expr: Box<Expr>,
        ty: Type,
    },
    ArrayInit(Vec<Expr>),
    StructInit {
        name: String,
        fields: Vec<(String, Expr)>,
    },
    If {
        cond: Box<Expr>,
        then: Block,
        els: Option<Block>,
    },
    While {
        cond: Box<Expr>,
        body: Block,
    },
    Loop(Block),
    For {
        id: usize,
        lo: Box<Expr>,
        hi: Box<Expr>,
        body: Block,
    },
    Block(Block),
    Unit,
    Global(String),
}

#[derive(Debug, Clone)]
pub struct CheckError {
    /// Index in the merged module, used to map spans back to imported files.
    pub item_index: Option<usize>,
    pub span: Span,
    pub message: String,
    pub help: Option<String>,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn unit_expr(sp: Span) -> Expr {
    Expr {
        kind: ExprKind::Unit,
        ty: Type::Unit,
        span: sp,
    }
}
impl ExprKind {
    fn typed(self, ty: Type, span: Span) -> Expr {
        Expr {
            kind: self,
            ty,
            span,
        }
    }
}

fn cast(expr: Expr, ty: &Type) -> Expr {
    let span = expr.span;
    ExprKind::Cast {
        expr: Box::new(expr),
        ty: ty.clone(),
    }
    .typed(ty.clone(), span)
}

fn ast_binop(o: a::BinOp) -> Option<HBin> {
    Some(match o {
        a::BinOp::Add => HBin::Add,
        a::BinOp::Sub => HBin::Sub,
        a::BinOp::Mul => HBin::Mul,
        a::BinOp::Div => HBin::Div,
        a::BinOp::Rem => HBin::Rem,
        a::BinOp::Shl => HBin::Shl,
        a::BinOp::Shr => HBin::Shr,
        a::BinOp::BitAnd => HBin::BitAnd,
        a::BinOp::BitOr => HBin::BitOr,
        a::BinOp::BitXor => HBin::BitXor,
        a::BinOp::Eq => HBin::Eq,
        a::BinOp::Ne => HBin::Ne,
        a::BinOp::Lt => HBin::Lt,
        a::BinOp::Le => HBin::Le,
        a::BinOp::Gt => HBin::Gt,
        a::BinOp::Ge => HBin::Ge,
        a::BinOp::And => HBin::And,
        a::BinOp::Or => HBin::Or,
        a::BinOp::Range => return None,
    })
}
fn ast_assignop(o: a::AssignOp) -> HBin {
    match o {
        a::AssignOp::Set => unreachable!(),
        a::AssignOp::Add => HBin::Add,
        a::AssignOp::Sub => HBin::Sub,
        a::AssignOp::Mul => HBin::Mul,
        a::AssignOp::Div => HBin::Div,
        a::AssignOp::Rem => HBin::Rem,
        a::AssignOp::BitAnd => HBin::BitAnd,
        a::AssignOp::BitOr => HBin::BitOr,
        a::AssignOp::BitXor => HBin::BitXor,
        a::AssignOp::Shl => HBin::Shl,
        a::AssignOp::Shr => HBin::Shr,
    }
}

// ---------------------------------------------------------------------------
// Checker
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Binding {
    id: usize,
    mutable: bool,
}

#[derive(Default)]
struct Checker<'a> {
    aliases: HashMap<String, Type>,
    funcs: HashMap<String, Signature>,
    const_fns: HashMap<&'a str, (usize, &'a a::FnDef)>,
    consts: HashMap<String, (ConstValue, Type)>,
    structs: HashMap<String, Vec<(String, Type)>>,
    statics: HashMap<String, Type>,
    cur_ret: Option<Type>,
    local_tys: Vec<Type>,
    scopes: Vec<HashMap<String, Binding>>,
    // One flag per active loop records whether a break can exit it.
    loop_breaks: Vec<bool>,
    exits: bool,
    item_index: Option<usize>,
    errors: Vec<CheckError>,
}

impl Checker<'_> {
    fn err(&mut self, span: Span, message: impl Into<String>) {
        self.errors.push(CheckError {
            item_index: self.item_index,
            span,
            message: message.into(),
            help: None,
        });
    }

    fn new_local(&mut self, name: &str, ty: Type, mutable: bool, span: Span) -> usize {
        let id = self.local_tys.len();
        self.local_tys.push(ty);
        let scope = self.scopes.last_mut().unwrap();
        if scope
            .insert(name.to_owned(), Binding { id, mutable })
            .is_some()
        {
            self.err(span, format!("duplicate binding `{name}` in this scope"));
        }
        id
    }

    fn lookup(&self, name: &str) -> Option<Binding> {
        self.scopes.iter().rev().find_map(|m| m.get(name).copied())
    }

    /// Evaluate once, then use the saved value wherever lowering needs a copy.
    fn capture(&mut self, expr: &mut Expr) -> Stmt {
        let span = expr.span;
        let id = self.local_tys.len();
        self.local_tys.push(expr.ty.clone());
        let local = ExprKind::Var(id).typed(expr.ty.clone(), span);
        let init = Some(std::mem::replace(expr, local));
        Stmt {
            kind: StmtKind::Let { id, init },
            span,
        }
    }

    fn try_type(&self, ty: &a::Ty) -> Result<Type, (Span, String)> {
        match ty {
            a::Ty::Named { segs, span } => {
                let name = segs.join("::");
                builtin_type(&name)
                    .or_else(|| self.aliases.get(&name).cloned())
                    .or_else(|| {
                        self.structs
                            .contains_key(&name)
                            .then(|| Type::Struct(name.clone()))
                    })
                    .ok_or_else(|| (*span, format!("unknown type `{name}`")))
            }
            a::Ty::Array { elem, len, .. } => {
                let elem = Box::new(self.try_type(elem)?);
                let len = const_eval::length(len, self).ok_or_else(|| {
                    (
                        len.span,
                        "array length must be a nonnegative compile-time integer".into(),
                    )
                })?;
                Ok(Type::Array { elem, len })
            }
            a::Ty::Ref { span, .. } | a::Ty::Ptr { span, .. } => {
                Err((*span, "references/pointers are not supported yet".into()))
            }
            a::Ty::Slice { span, .. } => Err((*span, "slices are not supported yet".into())),
        }
    }

    fn resolve_type(&mut self, ty: &a::Ty) -> Type {
        self.try_type(ty).unwrap_or_else(|(span, msg)| {
            self.err(span, msg);
            Type::Unit
        })
    }

    fn coerce(&mut self, expr: Expr, want: &Type) -> Expr {
        if expr.ty == *want {
            return expr;
        }
        if (expr.ty.is_int() && want.is_int()) || (expr.ty.is_float() && want.is_float()) {
            return cast(expr, want);
        }
        self.err(
            expr.span,
            format!(
                "type mismatch: expected `{}`, found `{}`",
                want.display(),
                expr.ty.display()
            ),
        );
        expr
    }

    fn check_expr(&mut self, e: &a::Expr, expect: Option<&Type>) -> Expr {
        let before = self.errors.len();
        let expr = self.infer_expr(e, expect);
        match expect {
            Some(want) if self.errors.len() == before => self.coerce(expr, want),
            _ => expr,
        }
    }

    fn check_name(&mut self, name: &str, sp: Span) -> Expr {
        if let Some(Binding { id, .. }) = self.lookup(name) {
            return ExprKind::Var(id).typed(self.local_tys[id].clone(), sp);
        }
        if let Some(ty) = self.statics.get(name) {
            return ExprKind::Global(name.to_owned()).typed(ty.clone(), sp);
        }
        let Some((value, ty)) = self.consts.get(name) else {
            self.err(sp, format!("unknown name `{name}`"));
            return unit_expr(sp);
        };
        let kind = match value {
            ConstValue::Int(v) => ExprKind::IntLit(*v),
            ConstValue::Float(v) => ExprKind::FloatLit(*v),
            ConstValue::Bool(v) => ExprKind::BoolLit(*v),
            ConstValue::Str(v) => ExprKind::Str(v.clone()),
            ConstValue::Array(_) | ConstValue::Repeat(..) => ExprKind::Global(name.to_owned()),
        };
        kind.typed(ty.clone(), sp)
    }

    fn infer_expr(&mut self, e: &a::Expr, expect: Option<&Type>) -> Expr {
        use a::ExprKind as E;
        let sp = e.span;
        match &e.kind {
            E::Lit(a::Lit::Int(text)) => {
                let Some(val) = parse_int_lit(text) else {
                    self.err(sp, format!("integer literal `{text}` out of range"));
                    return unit_expr(sp);
                };
                let ty = expect
                    .filter(|t| t.is_int())
                    .cloned()
                    .unwrap_or_else(Type::i64);
                ExprKind::IntLit(val).typed(ty, sp)
            }
            E::Lit(a::Lit::Bool(b)) => ExprKind::BoolLit(*b).typed(Type::Bool, sp),
            E::Lit(a::Lit::Char(v)) => ExprKind::IntLit(*v as i128).typed(Type::i64(), sp),
            E::Lit(a::Lit::Str(s)) => ExprKind::Str(decode_str(s)).typed(Type::Str, sp),
            E::Lit(a::Lit::Float(text)) => {
                let ty = expect
                    .filter(|t| t.is_float())
                    .cloned()
                    .unwrap_or(Type::F64);
                let Ok(value) = text.replace('_', "").parse::<f64>() else {
                    self.err(sp, format!("invalid float literal `{text}`"));
                    return unit_expr(sp);
                };
                ExprKind::FloatLit(value).typed(ty, sp)
            }
            E::Unit => unit_expr(sp),
            E::Ident(name) => self.check_name(name, sp),
            E::Path(segs) => self.check_name(&segs.join("::"), sp),
            E::StructLit { path, fields } => self.check_struct_lit(path, fields, sp),
            E::ArrayLit(items) => {
                let mut elem = match expect {
                    Some(Type::Array { elem, .. }) => Some((**elem).clone()),
                    _ => None,
                };
                let mut values = Vec::with_capacity(items.len());
                for item in items {
                    let value = self.check_expr(item, elem.as_ref());
                    elem.get_or_insert_with(|| value.ty.clone());
                    values.push(value);
                }
                let Some(elem) = elem else {
                    self.err(sp, "cannot infer the element type of an empty array");
                    return unit_expr(sp);
                };
                let ty = Type::Array {
                    elem: Box::new(elem),
                    len: values.len(),
                };
                ExprKind::ArrayInit(values).typed(ty, sp)
            }
            E::ArrayRepeat { value, len } => {
                let want = match expect {
                    Some(Type::Array { elem, .. }) => Some(elem.as_ref()),
                    _ => None,
                };
                let mut elem = self.check_expr(value, want);
                let mut size = const_eval::length(len, self);
                if self.cur_ret.is_none() {
                    // Initializers have already been evaluated, including lengths
                    // computed by a const fn. Only their types are needed here.
                    self.check_expr(len, Some(&Type::i64()));
                    if let Some(Type::Array { len, .. }) = expect {
                        size = size.or(Some(*len));
                    }
                }
                let Some(n) = size else {
                    self.err(
                        len.span,
                        "array repeat length must be a nonnegative compile-time integer",
                    );
                    return unit_expr(sp);
                };
                let ty = Type::Array {
                    elem: Box::new(elem.ty.clone()),
                    len: n,
                };
                if self.cur_ret.is_none() {
                    return ExprKind::ArrayInit(Vec::new()).typed(ty, sp);
                }
                let mut items = Vec::new();
                if items.try_reserve_exact(n).is_err() {
                    self.err(len.span, "array repeat is too large to expand");
                    return unit_expr(sp);
                }
                let simple = matches!(
                    elem.kind,
                    ExprKind::IntLit(_)
                        | ExprKind::FloatLit(_)
                        | ExprKind::BoolLit(_)
                        | ExprKind::Var(_)
                        | ExprKind::Global(_)
                        | ExprKind::Unit
                );
                let init = (!simple && n != 1).then(|| self.capture(&mut elem));
                items.resize(n, elem);
                let array = ExprKind::ArrayInit(items).typed(ty.clone(), sp);
                if let Some(init) = init {
                    let block = Block {
                        stmts: vec![init],
                        tail: Some(Box::new(array)),
                    };
                    ExprKind::Block(block).typed(ty, sp)
                } else {
                    array
                }
            }
            E::Unary { op, expr } => {
                let inner = self.check_expr(expr, None);
                let (op, valid) = match op {
                    a::UnaryOp::Neg => (HUn::Neg, inner.ty.is_numeric()),
                    a::UnaryOp::Not => (HUn::Not, inner.ty.is_bool()),
                    a::UnaryOp::BitNot => (HUn::BitNot, inner.ty.is_int()),
                    a::UnaryOp::Deref | a::UnaryOp::Ref => {
                        self.err(sp, "references/pointers are not supported yet");
                        return unit_expr(sp);
                    }
                };
                if !valid {
                    let reason = match op {
                        HUn::Neg => "unary `-` requires an integer or float",
                        HUn::Not => "unary `!` requires bool",
                        HUn::BitNot => "unary `~` requires an integer",
                    };
                    self.err(sp, format!("{reason}, found `{}`", inner.ty.display()));
                }
                let ty = inner.ty.clone();
                ExprKind::Unary {
                    op,
                    expr: Box::new(inner),
                }
                .typed(ty, sp)
            }
            E::Binary { op, lhs, rhs } => {
                let Some(op) = ast_binop(*op) else {
                    self.err(
                        sp,
                        "a range `..` is only valid as the iterable of a `for` loop",
                    );
                    return unit_expr(sp);
                };
                let lhs = self.check_expr(lhs, None);
                let exits = self.exits;
                let rhs = self.check_expr(rhs, None);
                if matches!(op, HBin::And | HBin::Or) {
                    self.exits = exits; // the right operand can be skipped
                }
                self.binary(op, lhs, rhs, sp)
            }
            E::Assign { op, lhs, rhs } => self.check_assign(*op, lhs, rhs, sp),
            E::Call { callee, args } => self.check_call(callee, args, sp),
            E::Cast { expr, ty } => {
                let inner = self.check_expr(expr, None);
                let target = self.resolve_type(ty);
                if !(inner.ty.is_numeric() || inner.ty.is_bool())
                    || !(target.is_numeric() || target.is_bool())
                {
                    self.err(
                        sp,
                        format!(
                            "cannot cast `{}` to `{}`",
                            inner.ty.display(),
                            target.display()
                        ),
                    );
                }
                cast(inner, &target)
            }
            E::Field { base, name } => {
                let base = self.check_expr(base, None);
                let Type::Struct(sn) = &base.ty else {
                    self.err(
                        sp,
                        format!(
                            "field access on `{}`, which is not a struct",
                            base.ty.display()
                        ),
                    );
                    return unit_expr(sp);
                };
                let Some(ty) = self.field_ty(sn, name) else {
                    self.err(sp, format!("struct `{sn}` has no field `{name}`"));
                    return unit_expr(sp);
                };
                ExprKind::Field {
                    base: Box::new(base),
                    name: name.clone(),
                }
                .typed(ty, sp)
            }
            E::Index { base, index } => {
                let base = self.check_expr(base, None);
                let index = self.check_expr(index, Some(&Type::i64()));
                let ty = match &base.ty {
                    Type::Array { elem, .. } => (**elem).clone(),
                    Type::Str => Type::i64(),
                    other => {
                        self.err(sp, format!("cannot index `{}`", other.display()));
                        return unit_expr(sp);
                    }
                };
                ExprKind::Index {
                    base: Box::new(base),
                    index: Box::new(index),
                }
                .typed(ty, sp)
            }
            E::If { cond, then, els } => self.check_if(cond, then, els.as_deref(), expect, sp),
            E::Block(b) => {
                let (block, exits) = self.check_block(b, expect);
                self.exits |= exits;
                let ty = if exits {
                    expect.cloned().unwrap_or(Type::Unit)
                } else {
                    block.ty()
                };
                ExprKind::Block(block).typed(ty, sp)
            }
            E::While { cond, body } => {
                let cond = Box::new(self.check_expr(cond, Some(&Type::Bool)));
                let (body, _) = self.check_loop_body(body);
                ExprKind::While { cond, body }.typed(Type::Unit, sp)
            }
            E::Loop(body) => {
                let (body, breaks) = self.check_loop_body(body);
                self.exits |= !breaks;
                let ty = if breaks {
                    Type::Unit
                } else {
                    expect.cloned().unwrap_or(Type::Unit)
                };
                ExprKind::Loop(body).typed(ty, sp)
            }
            E::For { name, iter, body } => {
                let E::Binary {
                    op: a::BinOp::Range,
                    lhs,
                    rhs,
                } = &iter.kind
                else {
                    self.err(iter.span, "`for` requires a range `lo..hi`");
                    return unit_expr(sp);
                };
                let lo = Box::new(self.check_expr(lhs, Some(&Type::i64())));
                let hi = Box::new(self.check_expr(rhs, Some(&Type::i64())));
                self.scopes.push(HashMap::new());
                let id = self.new_local(name, Type::i64(), false, sp);
                let (body, _) = self.check_loop_body(body);
                self.scopes.pop();
                ExprKind::For { id, lo, hi, body }.typed(Type::Unit, sp)
            }
        }
    }

    fn field_ty(&self, name: &str, field: &str) -> Option<Type> {
        self.structs
            .get(name)?
            .iter()
            .find(|(n, _)| n == field)
            .map(|(_, t)| t.clone())
    }

    fn check_struct_lit(
        &mut self,
        path: &[String],
        fields: &[(String, a::Expr)],
        sp: Span,
    ) -> Expr {
        let mut name = path.join("::");
        if let Some(Type::Struct(canonical)) = self.aliases.get(&name) {
            name = canonical.clone();
        }
        if !self.structs.contains_key(&name) {
            self.err(sp, format!("unknown struct `{name}`"));
            return unit_expr(sp);
        }
        let mut seen = HashSet::new();
        let mut checked = Vec::new();
        for (field, expr) in fields {
            if !seen.insert(field) {
                self.err(
                    expr.span,
                    format!("duplicate field `{field}` in `{name}` literal"),
                );
            }
            match self.field_ty(&name, field) {
                Some(ty) => checked.push((field.clone(), self.check_expr(expr, Some(&ty)))),
                None => self.err(expr.span, format!("struct `{name}` has no field `{field}`")),
            }
        }
        let missing: Vec<_> = self.structs[&name]
            .iter()
            .filter(|(field, _)| !seen.contains(field))
            .map(|(field, _)| field.clone())
            .collect();
        for field in missing {
            self.err(sp, format!("missing field `{field}` in `{name}` literal"));
        }
        ExprKind::StructInit {
            name: name.clone(),
            fields: checked,
        }
        .typed(Type::Struct(name), sp)
    }

    fn binary(&mut self, op: HBin, lhs: Expr, rhs: Expr, sp: Span) -> Expr {
        use HBin::*;
        if lhs.ty == Type::Str && rhs.ty == Type::Str && matches!(op, Add | Eq | Ne) {
            let (func, ty) = if op == Add {
                ("concat", Type::Str)
            } else {
                ("str_eq", Type::Bool)
            };
            let call = ExprKind::Call {
                func: func.into(),
                args: vec![lhs, rhs],
            }
            .typed(ty, sp);
            return if op == Ne {
                ExprKind::Unary {
                    op: HUn::Not,
                    expr: Box::new(call),
                }
                .typed(Type::Bool, sp)
            } else {
                call
            };
        }

        let comparison = matches!(op, Eq | Ne | Lt | Le | Gt | Ge);
        let common = match op {
            And | Or => (lhs.ty.is_bool() && rhs.ty.is_bool()).then_some(Type::Bool),
            Eq | Ne if lhs.ty.is_bool() && rhs.ty.is_bool() => Some(Type::Bool),
            Rem | Shl | Shr | BitAnd | BitOr | BitXor => unify_int(&lhs.ty, &rhs.ty),
            _ => unify_int(&lhs.ty, &rhs.ty).or_else(|| unify_float(&lhs.ty, &rhs.ty)),
        };
        let Some(common) = common else {
            let (a, b) = (lhs.ty.display(), rhs.ty.display());
            let msg = if comparison {
                format!("cannot compare {a} with {b}")
            } else {
                format!("invalid operands for `{}`: {a} and {b}", op.symbol())
            };
            self.err(sp, msg);
            return unit_expr(sp);
        };
        let lhs = Box::new(self.coerce(lhs, &common));
        let rhs = Box::new(self.coerce(rhs, &common));
        let ty = if comparison { Type::Bool } else { common };
        ExprKind::Binary { op, lhs, rhs }.typed(ty, sp)
    }

    fn check_assign(&mut self, op: a::AssignOp, lhs: &a::Expr, rhs: &a::Expr, sp: Span) -> Expr {
        use a::ExprKind as E;
        let mut root = lhs;
        while let E::Field { base, .. } | E::Index { base, .. } = &root.kind {
            root = base;
        }
        let name = match &root.kind {
            E::Ident(name) => name.clone(),
            E::Path(segs) => segs.join("::"),
            _ => {
                self.err(
                    root.span,
                    "invalid assignment target (expected a variable, field, or index)",
                );
                return unit_expr(sp);
            }
        };
        match self.lookup(&name) {
            Some(Binding { mutable: false, .. }) => {
                self.err(
                    root.span,
                    format!("cannot assign to immutable binding `{name}`"),
                );
                return unit_expr(sp);
            }
            None if self.consts.contains_key(&name) => {
                self.err(root.span, format!("cannot assign to constant `{name}`"));
                return unit_expr(sp);
            }
            _ => {}
        }

        let mut read = self.check_expr(lhs, None);
        let ty = read.ty.clone();
        let mut temps = Vec::new();
        let compound = op != a::AssignOp::Set;
        let Some(place) = self.place(&mut read, compound, &mut temps) else {
            return unit_expr(sp);
        };
        let rhs = self.check_expr(rhs, Some(&ty));
        let value = if compound {
            self.binary(ast_assignop(op), read, rhs, sp)
        } else {
            rhs
        };
        let assign = ExprKind::Assign {
            place: Box::new(place),
            value: Box::new(value),
        }
        .typed(ty.clone(), sp);
        if temps.is_empty() {
            assign
        } else {
            ExprKind::Block(Block {
                stmts: temps,
                tail: Some(Box::new(assign)),
            })
            .typed(ty, sp)
        }
    }

    fn place(&mut self, read: &mut Expr, compound: bool, temps: &mut Vec<Stmt>) -> Option<Place> {
        Some(match &mut read.kind {
            ExprKind::Var(id) => Place::Var(*id),
            ExprKind::Global(name) => Place::Global(name.clone()),
            ExprKind::Field { base, name } => {
                Place::Field(Box::new(self.place(base, compound, temps)?), name.clone())
            }
            ExprKind::Index { base, index } => {
                if base.ty == Type::Str {
                    self.err(read.span, "cannot assign to a string index");
                    return None;
                }
                let base = Box::new(self.place(base, compound, temps)?);
                // A compound write reads the old value and writes the new one.
                // Capture the index once, including any side effects.
                if compound && !matches!(index.kind, ExprKind::IntLit(_)) {
                    temps.push(self.capture(index));
                }
                Place::Index(base, index.clone())
            }
            _ => return None, // the target expression already produced a diagnostic
        })
    }

    fn check_call(&mut self, callee: &a::Expr, args: &[a::Expr], sp: Span) -> Expr {
        let a::ExprKind::Ident(name) = &callee.kind else {
            self.err(callee.span, "expression is not callable");
            return unit_expr(sp);
        };
        if self.lookup(name).is_some() {
            self.err(callee.span, format!("binding `{name}` is not callable"));
            return unit_expr(sp);
        }
        let Some((params, ret)) = builtin_signature(name).or_else(|| self.funcs.get(name).cloned())
        else {
            self.err(callee.span, format!("unknown function `{name}`"));
            return unit_expr(sp);
        };
        if args.len() != params.len() {
            self.err(
                sp,
                format!(
                    "`{name}` expects {} argument(s), found {}",
                    params.len(),
                    args.len()
                ),
            );
            return unit_expr(sp);
        }
        let mut checked = Vec::with_capacity(args.len());
        for (arg, param) in args.iter().zip(&params) {
            if *param == Type::Str {
                let expr = self.check_expr(arg, None);
                if name == "len" {
                    if let Type::Array { len, .. } = expr.ty {
                        let length = ExprKind::IntLit(len as i128).typed(Type::i64(), sp);
                        if matches!(expr.kind, ExprKind::Var(_) | ExprKind::Global(_)) {
                            return length;
                        }
                        // Preserve effects and bounds checks in e.g. len(make_array()).
                        let stmt = Stmt {
                            kind: StmtKind::Expr(expr),
                            span: arg.span,
                        };
                        let block = Block {
                            stmts: vec![stmt],
                            tail: Some(Box::new(length)),
                        };
                        return ExprKind::Block(block).typed(Type::i64(), sp);
                    }
                }
                if expr.ty != Type::Str {
                    let what = if name == "len" {
                        "a string or array"
                    } else {
                        "a string"
                    };
                    self.err(
                        arg.span,
                        format!("`{name}` expects {what}, found `{}`", expr.ty.display()),
                    );
                }
                checked.push(expr);
            } else {
                checked.push(self.check_expr(arg, Some(param)));
            }
        }
        ExprKind::Call {
            func: name.clone(),
            args: checked,
        }
        .typed(ret, sp)
    }

    fn check_if(
        &mut self,
        cond: &a::Expr,
        then: &a::Block,
        els: Option<&a::Expr>,
        expect: Option<&Type>,
        sp: Span,
    ) -> Expr {
        let cond = Box::new(self.check_expr(cond, Some(&Type::Bool)));
        let (mut then, then_exits) = self.check_block(then, expect.filter(|_| els.is_some()));
        let Some(other) = els else {
            if !then_exits && then.ty() != Type::Unit {
                self.err(sp, "an `if` producing a value requires an `else` branch");
            }
            return ExprKind::If {
                cond,
                then,
                els: None,
            }
            .typed(Type::Unit, sp);
        };
        let (mut els, else_exits) = if let a::ExprKind::Block(block) = &other.kind {
            self.check_block(block, expect)
        } else {
            let outer = std::mem::take(&mut self.exits);
            let tail = self.check_expr(other, expect);
            let exits = std::mem::replace(&mut self.exits, outer);
            (
                Block {
                    stmts: Vec::new(),
                    tail: Some(Box::new(tail)),
                },
                exits,
            )
        };

        // Only paths reaching the join must produce a value of the common type.
        let (a, b) = (then.ty(), els.ty());
        let ty = match (then_exits, else_exits) {
            (true, true) => {
                self.exits = true;
                expect.cloned().unwrap_or(Type::Unit)
            }
            (true, false) => b,
            (false, true) => a,
            (false, false) if a == b => a,
            (false, false) => {
                if let Some(common) = unify_int(&a, &b).or_else(|| unify_float(&a, &b)) {
                    for block in [&mut then, &mut els] {
                        block.tail = block
                            .tail
                            .take()
                            .map(|e| Box::new(self.coerce(*e, &common)));
                    }
                    common
                } else {
                    self.err(
                        sp,
                        format!(
                            "incompatible `if` branches: `{}` and `{}`",
                            a.display(),
                            b.display()
                        ),
                    );
                    Type::Unit
                }
            }
        };
        ExprKind::If {
            cond,
            then,
            els: Some(els),
        }
        .typed(ty, sp)
    }

    fn check_loop_body(&mut self, body: &a::Block) -> (Block, bool) {
        self.loop_breaks.push(false);
        let (body, _) = self.check_block(body, None);
        (body, self.loop_breaks.pop().unwrap())
    }

    fn check_block(&mut self, b: &a::Block, expect: Option<&Type>) -> (Block, bool) {
        self.scopes.push(HashMap::new());
        let result = self.check_contents(b, expect);
        self.scopes.pop();
        result
    }

    /// The second result says whether control always leaves before the block's end.
    fn check_contents(&mut self, b: &a::Block, expect: Option<&Type>) -> (Block, bool) {
        let outer = std::mem::take(&mut self.exits);
        let stmts = b.stmts.iter().map(|s| self.check_stmt(s)).collect();
        let tail = b
            .tail
            .as_ref()
            .map(|e| Box::new(self.check_expr(e, expect)));
        let exits = std::mem::replace(&mut self.exits, outer);
        (Block { stmts, tail }, exits)
    }

    fn check_stmt(&mut self, s: &a::Stmt) -> Stmt {
        let kind = match &s.kind {
            a::StmtKind::Let {
                name,
                ty,
                init,
                mutable,
            } => {
                let declared = ty.as_ref().map(|t| self.resolve_type(t));
                let init = init.as_ref().map(|e| self.check_expr(e, declared.as_ref()));
                let ty = declared.or_else(|| init.as_ref().map(|e| e.ty.clone())).unwrap_or_else(|| {
                    self.err(s.span, "cannot infer the type of this binding (add `: type` or an initializer)");
                    Type::Unit
                });
                let id = self.new_local(name, ty, *mutable, s.span);
                StmtKind::Let { id, init }
            }
            a::StmtKind::Expr(e) => StmtKind::Expr(self.check_expr(e, None)),
            a::StmtKind::Return(e) => {
                if self.cur_ret.is_none() {
                    self.err(s.span, "`return` outside a function");
                }
                let want = self.cur_ret.clone().unwrap_or(Type::Unit);
                if e.is_none() && want != Type::Unit {
                    self.err(
                        s.span,
                        format!("expected a `{}` value from this function", want.display()),
                    );
                }
                let ret = e.as_ref().map(|e| self.check_expr(e, Some(&want)));
                self.exits = true;
                StmtKind::Return(ret)
            }
            a::StmtKind::Break => {
                if let Some(breaks) = self.loop_breaks.last_mut() {
                    *breaks |= !self.exits;
                } else {
                    self.err(s.span, "`break` outside a loop");
                }
                self.exits = true;
                StmtKind::Break
            }
            a::StmtKind::Continue => {
                if self.loop_breaks.is_empty() {
                    self.err(s.span, "`continue` outside a loop");
                }
                self.exits = true;
                StmtKind::Continue
            }
        };
        Stmt { kind, span: s.span }
    }

    fn check_function(&mut self, f: &a::FnDef, span: Span) -> Func {
        let (params, ret) = self.funcs[&f.name].clone();
        self.cur_ret = Some(ret.clone());
        self.scopes.push(HashMap::new());
        for (p, ty) in f.params.iter().zip(params) {
            self.new_local(&p.name, ty, true, span);
        }
        let (body, exits) = self.check_contents(&f.body, Some(&ret));
        if !exits && body.tail.is_none() && ret != Type::Unit {
            self.err(
                f.body.span,
                format!(
                    "function `{}` can finish without returning `{}`",
                    f.name,
                    ret.display()
                ),
            );
        }
        self.scopes.pop();
        let local_tys = std::mem::take(&mut self.local_tys);
        Func {
            name: f.name.clone(),
            ret,
            arity: f.params.len(),
            local_tys,
            body,
        }
    }
}

impl Block {
    fn ty(&self) -> Type {
        self.tail
            .as_ref()
            .map(|e| e.ty.clone())
            .unwrap_or(Type::Unit)
    }
}

// ---------------------------------------------------------------------------
// Module declarations
// ---------------------------------------------------------------------------

type Alias<'a> = (usize, &'a str, &'a a::Ty);

impl Checker<'_> {
    fn resolve_aliases(&mut self, pending: &mut Vec<Alias<'_>>) {
        loop {
            let before = pending.len();
            pending.retain(|&(_, name, ty)| {
                if let Ok(ty) = self.try_type(ty) {
                    self.aliases.insert(name.to_owned(), ty);
                    false
                } else {
                    true
                }
            });
            if pending.len() == before {
                break;
            }
        }
    }

    fn check_constants(
        &mut self,
        module: &a::Module,
        mut pending: Vec<Alias<'_>>,
    ) -> Vec<(String, Type, ConstValue)> {
        use a::ItemKind::{Const, Static};
        // Scalar aliases and literal lengths can be resolved immediately. A
        // named array length may itself be used by a later constant's type.
        self.resolve_aliases(&mut pending);
        let globals = loop {
            let mut errors = Vec::new();
            self.consts = const_eval::evaluate(module, &self.aliases, &mut errors);
            let mut globals = Vec::new();
            for item in &module.items {
                match &item.kind {
                    Static { name, .. } => {
                        // A mutable static is never a constant in a length or expression.
                        if let Some((value, ty)) = self.consts.remove(name) {
                            self.statics.insert(name.clone(), ty.clone());
                            globals.push((name.clone(), ty, value));
                        }
                    }
                    Const { name, .. } => {
                        if let Some((value, ty @ Type::Array { .. })) = self.consts.get(name) {
                            globals.push((name.clone(), ty.clone(), value.clone()));
                        }
                    }
                    _ => {}
                }
            }
            let before = pending.len();
            self.resolve_aliases(&mut pending);
            if errors.is_empty() || pending.len() == before {
                self.errors.extend(errors);
                break globals;
            }
        };
        // Diagnose a missing type or bad length at the declaration that uses it.
        // A chain ending in such an error is not a cycle.
        let mut unresolved: HashSet<_> = pending.iter().map(|&(_, name, _)| name).collect();
        while !pending.is_empty() {
            let before = pending.len();
            pending.retain(|&(index, name, ty)| {
                let mut target = ty;
                while let a::Ty::Array { elem, .. } = target {
                    target = elem;
                }
                if let a::Ty::Named { segs, .. } = target {
                    if segs.len() == 1 && unresolved.contains(segs[0].as_str()) {
                        return true;
                    }
                }
                self.item_index = Some(index);
                let resolved = self.resolve_type(ty);
                self.aliases.insert(name.to_owned(), resolved);
                unresolved.remove(name);
                false
            });
            if before == pending.len() {
                break;
            }
        }
        for (index, name, _) in pending {
            self.item_index = Some(index);
            self.err(
                module.items[index].span,
                format!("cyclic type alias dependency for `{name}`"),
            );
        }
        globals
    }

    // Evaluation visits only the chosen branch or short-circuit operand. Check
    // the rest using the same signatures and rules as an ordinary expression.
    fn check_initializer(&mut self, name: &str, value: &a::Expr) {
        let ty = self
            .statics
            .get(name)
            .or_else(|| self.consts.get(name).map(|(_, ty)| ty));
        if let Some(ty) = ty.cloned() {
            self.check_expr(value, Some(&ty));
            self.local_tys.clear();
            self.exits = false;
        }
    }

    fn define_struct(&mut self, def: &a::StructDef) -> StructDef {
        let mut names = HashSet::new();
        let mut fields = Vec::new();
        for field in &def.fields {
            if !names.insert(&field.name) {
                self.err(
                    field.span,
                    format!("duplicate field `{}` in struct `{}`", field.name, def.name),
                );
            }
            fields.push((field.name.clone(), self.resolve_type(&field.ty)));
        }
        self.structs.insert(def.name.clone(), fields.clone());
        StructDef {
            name: def.name.clone(),
            fields,
        }
    }

    // A back edge through a field (including an array element) means the
    // containing value would have to contain itself by value.
    fn struct_cycle<'a>(
        &'a self,
        name: &'a str,
        visiting: &mut HashMap<&'a str, bool>,
    ) -> Option<&'a str> {
        if let Some(active) = visiting.get(name) {
            return active.then_some(name);
        }
        visiting.insert(name, true);
        let cycle = self.structs[name].iter().find_map(|(_, ty)| {
            let mut ty = ty;
            while let Type::Array { elem, .. } = ty {
                ty = elem;
            }
            match ty {
                Type::Struct(inner) => self.struct_cycle(inner, visiting),
                _ => None,
            }
        });
        visiting.insert(name, false);
        cycle
    }
}

pub fn check(module: &a::Module) -> (Program, Vec<CheckError>) {
    use a::ItemKind as Item;
    let mut checker = Checker::default();
    let mut names = HashMap::new();
    let mut aliases = Vec::new();
    let mut struct_defs = Vec::new();
    let mut functions = Vec::new();

    // Declare names first so types and bodies can refer to later items.
    for (index, item) in module.items.iter().enumerate() {
        checker.item_index = Some(index);
        let name = match &item.kind {
            Item::Fn(f) => &f.name,
            Item::Struct(s) => &s.name,
            Item::Enum(e) => &e.name,
            Item::TypeAlias { name, .. } | Item::Const { name, .. } | Item::Static { name, .. } => {
                name
            }
            Item::Import { .. } => {
                checker.err(item.span, "unresolved `import`");
                continue;
            }
        };
        if names.contains_key(name.as_str())
            || builtin_type(name).is_some()
            || builtin_signature(name).is_some()
        {
            checker.err(item.span, format!("duplicate name `{name}`"));
            continue;
        }
        names.insert(name.as_str(), index);
        match &item.kind {
            Item::Struct(s) => {
                checker.structs.insert(name.clone(), Vec::new());
                struct_defs.push((index, s));
            }
            Item::TypeAlias { ty, .. } => aliases.push((index, name.as_str(), ty)),
            Item::Enum(_) => {
                checker.aliases.insert(name.clone(), Type::i64());
            }
            Item::Fn(f) => {
                if f.is_const {
                    checker.const_fns.insert(&f.name, (index, f));
                }
                functions.push((index, f));
            }
            _ => {}
        }
    }

    let globals = checker.check_constants(module, aliases);
    let mut structs = Vec::new();
    for (index, def) in struct_defs {
        checker.item_index = Some(index);
        structs.push(checker.define_struct(def));
    }
    let mut visiting = HashMap::new();
    let mut cycles = Vec::new();
    for def in &structs {
        if let Some(name) = checker.struct_cycle(&def.name, &mut visiting) {
            cycles.push((names[name], name.to_owned()));
        }
    }
    for (index, name) in cycles {
        checker.item_index = Some(index);
        checker.err(
            module.items[index].span,
            format!("cyclic struct `{name}` contains itself by value"),
        );
    }

    for &(index, f) in &functions {
        checker.item_index = Some(index);
        let params = f
            .params
            .iter()
            .map(|p| checker.resolve_type(&p.ty))
            .collect();
        let ret = f
            .ret
            .as_ref()
            .map(|t| checker.resolve_type(t))
            .unwrap_or(Type::Unit);
        checker.funcs.insert(f.name.clone(), (params, ret));
    }
    for (index, item) in module.items.iter().enumerate() {
        checker.item_index = Some(index);
        match &item.kind {
            Item::Const { name, value, .. } | Item::Static { name, value, .. } => {
                checker.check_initializer(name, value);
            }
            Item::Enum(e) => {
                for variant in &e.variants {
                    if let Some(value) = &variant.value {
                        checker.check_initializer(&format!("{}::{}", e.name, variant.name), value);
                    }
                }
            }
            _ => {}
        }
    }
    let mut funcs = Vec::new();
    for (index, f) in functions {
        checker.item_index = Some(index);
        funcs.push(checker.check_function(f, module.items[index].span));
    }
    (
        Program {
            funcs,
            structs,
            globals,
        },
        checker.errors,
    )
}
