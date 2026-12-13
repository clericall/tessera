//! Compile-time values shared by the backends. Evaluate declarations on demand
//! so a constant can depend on a later declaration, including through a call.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use tessera_ast::{self as a, Expr, ExprKind as E, ItemKind, Lit, StmtKind, Ty};
use tessera_lexer::Span;

use super::{
    ast_assignop, ast_binop, builtin_signature, builtin_type, decode_str, parse_int_lit,
    unify_float, unify_int, CheckError, HBin, Type,
};

#[derive(Debug, Clone, PartialEq)]
pub enum ConstValue {
    Int(i128),
    Float(f64),
    Bool(bool),
    Str(String),
    Array(Vec<ConstValue>),
    Repeat(Box<ConstValue>, usize),
}

use ConstValue as V;
type Value = (ConstValue, Type);
type Values = HashMap<String, Value>;

// The depth limit also covers nested expressions and chains of declarations.
// The work limit charges even empty loop bodies and copies of aggregate values.
const MAX_DEPTH: usize = 64;
const MAX_STEPS: usize = 2_000_000;

enum Definition<'a> {
    Init(Option<&'a Ty>, &'a Expr),
    Variant(&'a a::Variant, Option<String>),
}

// Control transfers must propagate through arbitrary expressions (including
// block tails) to the nearest enclosing loop or function.
enum Exit {
    Error(CheckError),
    Return(Span, Option<Value>),
    Break(Span),
    Continue(Span),
}

type Eval<T> = Result<T, Exit>;

struct Local<'a> {
    name: &'a str,
    mutable: bool,
    value: Value,
}

#[derive(Default)]
struct Locals<'a> {
    bindings: Vec<Local<'a>>,
    return_ty: Option<Type>,
}

struct Evaluator<'a> {
    aliases: &'a HashMap<String, Type>,
    enums: HashSet<&'a str>,
    functions: HashMap<&'a str, (usize, &'a a::FnDef)>,
    statics: HashSet<&'a str>,
    pending: HashMap<String, (usize, Definition<'a>)>,
    active: HashSet<String>,
    values: Cow<'a, Values>,
    item_index: Option<usize>,
    depth: usize,
    steps: usize,
}

pub(super) fn evaluate(
    module: &a::Module,
    aliases: &HashMap<String, Type>,
    errors: &mut Vec<CheckError>,
) -> HashMap<String, (ConstValue, Type)> {
    let mut eval = Evaluator::new(aliases);
    let mut order = Vec::new();
    for (i, item) in module.items.iter().enumerate() {
        let mut define = |name: String, span, def| {
            use std::collections::hash_map::Entry;
            match eval.pending.entry(name) {
                Entry::Occupied(entry) => errors.push(CheckError {
                    item_index: Some(i),
                    span,
                    message: format!("duplicate constant or static `{}`", entry.key()),
                    help: None,
                }),
                Entry::Vacant(entry) => {
                    order.push((entry.key().clone(), span));
                    entry.insert((i, def));
                }
            }
        };
        match &item.kind {
            ItemKind::Const { name, ty, value } => {
                define(
                    name.clone(),
                    item.span,
                    Definition::Init(ty.as_ref(), value),
                );
            }
            ItemKind::Static { name, ty, value } => {
                eval.statics.insert(name);
                define(name.clone(), item.span, Definition::Init(Some(ty), value));
            }
            ItemKind::Enum(en) => {
                eval.enums.insert(&en.name);
                let mut previous = None;
                for v in &en.variants {
                    let name = format!("{}::{}", en.name, v.name);
                    define(name.clone(), v.span, Definition::Variant(v, previous));
                    previous = Some(name);
                }
            }
            ItemKind::Fn(f) if f.is_const => {
                eval.functions.insert(&f.name, (i, f));
            }
            _ => {}
        }
    }

    // Purity is a property of the whole definition, even for an unused
    // function or a branch that a particular call will never execute.
    for (i, item) in module.items.iter().enumerate() {
        if let ItemKind::Fn(f) = &item.kind {
            if f.is_const {
                eval.item_index = Some(i);
                let mut bound = f.params.iter().map(|p| p.name.as_str()).collect();
                if let Err(Exit::Error(err)) = eval.pure_block(&f.body, &mut bound) {
                    errors.push(err);
                    eval.functions.remove(f.name.as_str());
                }
            }
        }
    }
    for (name, span) in order {
        if eval.pending.contains_key(&name) {
            eval.steps = MAX_STEPS;
            if let Err(Exit::Error(err)) = eval.resolve(&name, span) {
                errors.push(err);
            }
        }
    }
    eval.values.into_owned()
}

/// The checker has already evaluated the named constants. Borrow their values
/// so that checking a length does not copy every table in the program.
pub(super) fn length(e: &Expr, checker: &super::Checker<'_>) -> Option<usize> {
    let mut eval = Evaluator::new(&checker.aliases);
    eval.values = Cow::Borrowed(&checker.consts);
    eval.functions.clone_from(&checker.const_fns);
    eval.pure(e, &mut Vec::new()).ok()?;
    eval.array_len(e, &mut Locals::default()).ok()
}

impl<'a> Evaluator<'a> {
    fn new(aliases: &'a HashMap<String, Type>) -> Self {
        Self {
            aliases,
            enums: HashSet::new(),
            functions: HashMap::new(),
            statics: HashSet::new(),
            pending: HashMap::new(),
            active: HashSet::new(),
            values: Cow::Owned(HashMap::new()),
            item_index: None,
            depth: 0,
            steps: MAX_STEPS,
        }
    }

    fn error(&self, span: Span, message: impl Into<String>) -> Exit {
        Exit::Error(CheckError {
            item_index: self.item_index,
            span,
            message: message.into(),
            help: None,
        })
    }

    fn escaped(&self, exit: Exit) -> Exit {
        match exit {
            Exit::Return(span, _) => self.error(span, "`return` outside a const fn"),
            Exit::Break(span) | Exit::Continue(span) => {
                self.error(span, "loop control outside a loop")
            }
            err => err,
        }
    }

    fn spend(&mut self, span: Span, cost: usize) -> Eval<()> {
        self.steps = self
            .steps
            .checked_sub(cost)
            .ok_or_else(|| self.error(span, "constant evaluation exceeded the step limit"))?;
        Ok(())
    }

    fn nested<T>(&mut self, span: Span, f: impl FnOnce(&mut Self) -> Eval<T>) -> Eval<T> {
        if self.depth >= MAX_DEPTH {
            return Err(self.error(span, "constant evaluation exceeded the recursion limit"));
        }
        self.depth += 1;
        let result = f(self);
        self.depth -= 1;
        result
    }

    fn resolve(&mut self, name: &str, span: Span) -> Eval<()> {
        if self.values.contains_key(name) {
            return Ok(());
        }
        if self.active.contains(name) {
            return Err(self.error(
                span,
                format!("cyclic constant definition involving `{name}`"),
            ));
        }
        let (index, def) = self
            .pending
            .remove(name)
            .ok_or_else(|| self.error(span, format!("unknown or invalid constant `{name}`")))?;
        self.active.insert(name.to_owned());
        let caller = self.item_index.replace(index);
        let result = self
            .nested(span, |ev| ev.initializer(def))
            .map_err(|e| self.escaped(e));
        self.item_index = caller;
        self.active.remove(name);
        self.values.to_mut().insert(name.to_owned(), result?);
        Ok(())
    }

    fn initializer(&mut self, def: Definition<'a>) -> Eval<Value> {
        let mut locals = Locals::default();
        match def {
            Definition::Init(ty, expr) => {
                self.pure(expr, &mut Vec::new())?;
                let ty = ty.map(|t| self.ty(t)).transpose()?;
                self.typed(expr, &mut locals, ty.as_ref())
            }
            Definition::Variant(v, previous) => {
                if let Some(expr) = &v.value {
                    self.pure(expr, &mut Vec::new())?;
                    let value = self.value(expr, &mut locals)?;
                    self.coerce(value, &Type::i64(), expr.span)
                } else if let Some(name) = previous {
                    self.resolve(&name, v.span)?;
                    let Some((V::Int(prev), _)) = self.values.get(&name) else {
                        return Err(self.error(v.span, "expected an integer enum value"));
                    };
                    Ok(int(prev.wrapping_add(1), Type::i64()))
                } else {
                    Ok(int(0, Type::i64()))
                }
            }
        }
    }

    fn pure_block(&mut self, block: &'a a::Block, bound: &mut Vec<&'a str>) -> Eval<()> {
        let start = bound.len();
        for stmt in &block.stmts {
            match &stmt.kind {
                StmtKind::Let { name, init, .. } => {
                    if let Some(init) = init {
                        self.pure(init, bound)?;
                    }
                    bound.push(name);
                }
                StmtKind::Expr(e) | StmtKind::Return(Some(e)) => self.pure(e, bound)?,
                _ => {}
            }
        }
        if let Some(tail) = &block.tail {
            self.pure(tail, bound)?;
        }
        bound.truncate(start);
        Ok(())
    }

    fn pure(&mut self, e: &'a Expr, bound: &mut Vec<&'a str>) -> Eval<()> {
        self.nested(e.span, |ev| {
            match &e.kind {
                E::Ident(name)
                    if ev.statics.contains(name.as_str()) && !bound.contains(&name.as_str()) =>
                {
                    return Err(ev.error(
                        e.span,
                        format!("constant cannot access mutable static `{name}`"),
                    ));
                }
                E::Call { callee, args } => {
                    let E::Ident(name) = &callee.kind else {
                        return Err(ev.error(callee.span, "expected a const fn name"));
                    };
                    let builtin = matches!(
                        name.as_str(),
                        "popcount"
                            | "ctz"
                            | "clz"
                            | "pext"
                            | "pdep"
                            | "btable_index"
                            | "rotl"
                            | "rotr"
                            | "clmul"
                            | "len"
                            | "str_eq"
                            | "int_str"
                            | "concat"
                            | "substr"
                    );
                    if bound.contains(&name.as_str())
                        || !(builtin || ev.functions.contains_key(name.as_str()))
                    {
                        return Err(ev.error(
                            callee.span,
                            format!("`{name}` is not a const fn or pure builtin"),
                        ));
                    }
                    for arg in args {
                        ev.pure(arg, bound)?;
                    }
                }
                E::Block(b) | E::Loop(b) => ev.pure_block(b, bound)?,
                E::While { cond, body } => {
                    ev.pure(cond, bound)?;
                    ev.pure_block(body, bound)?;
                }
                E::For { name, iter, body } => {
                    ev.pure(iter, bound)?;
                    bound.push(name);
                    ev.pure_block(body, bound)?;
                    bound.pop();
                }
                E::If { cond, then, els } => {
                    ev.pure(cond, bound)?;
                    ev.pure_block(then, bound)?;
                    if let Some(els) = els {
                        ev.pure(els, bound)?;
                    }
                }
                E::ArrayLit(items) => {
                    for item in items {
                        ev.pure(item, bound)?;
                    }
                }
                E::Unary { expr, .. } | E::Cast { expr, .. } | E::Field { base: expr, .. } => {
                    ev.pure(expr, bound)?
                }
                E::Index {
                    base: lhs,
                    index: rhs,
                }
                | E::ArrayRepeat {
                    value: lhs,
                    len: rhs,
                }
                | E::Assign { lhs, rhs, .. }
                | E::Binary { lhs, rhs, .. } => {
                    ev.pure(lhs, bound)?;
                    ev.pure(rhs, bound)?;
                }
                E::StructLit { fields, .. } => {
                    for (_, expr) in fields {
                        ev.pure(expr, bound)?;
                    }
                }
                E::Unit | E::Ident(_) | E::Path(_) | E::Lit(_) => {}
            }
            Ok(())
        })
    }

    fn ty(&mut self, ty: &'a Ty) -> Eval<Type> {
        match ty {
            Ty::Named { segs, span } => {
                let name = segs.join("::");
                let ty = builtin_type(&name)
                    .or_else(|| self.aliases.get(&name).cloned())
                    .or_else(|| self.enums.contains(name.as_str()).then(Type::i64));
                match ty {
                    Some(Type::Unit | Type::Struct(_)) | None => Err(self.error(
                        *span,
                        format!("unknown or unsupported constant type `{name}`"),
                    )),
                    Some(t) => Ok(t),
                }
            }
            Ty::Array { elem, len, span } => self.nested(*span, |ev| {
                Ok(Type::Array {
                    elem: Box::new(ev.ty(elem)?),
                    len: ev.array_len(len, &mut Locals::default())?,
                })
            }),
            Ty::Slice { span, .. } | Ty::Ptr { span, .. } | Ty::Ref { span, .. } => {
                Err(self.error(*span, "unsupported constant type"))
            }
        }
    }

    fn array_len(&mut self, e: &'a Expr, locals: &mut Locals<'a>) -> Eval<usize> {
        if let (V::Int(n), _) = self.value(e, locals)? {
            if let Ok(n) = usize::try_from(n) {
                if n <= isize::MAX as usize {
                    return Ok(n);
                }
            }
        }
        Err(self.error(
            e.span,
            "array length must be a nonnegative compile-time integer",
        ))
    }

    fn coerce(&self, (v, ty): Value, want: &Type, span: Span) -> Eval<Value> {
        if ty == *want {
            return Ok((v, ty));
        }
        match (v, &ty, want) {
            (V::Int(i), _, Type::Int { .. }) => Ok(int(i, want.clone())),
            (V::Float(f), _, Type::F32 | Type::F64) => Ok(float(f, want.clone())),
            (v, Type::Array { elem, len }, Type::Array { elem: to, len: n }) => {
                if len != n {
                    return Err(
                        self.error(span, format!("constant array length {len}, expected {n}"))
                    );
                }
                let convert = |x| {
                    self.coerce((x, (**elem).clone()), to, span)
                        .map(|pair| pair.0)
                };
                let array = match v {
                    V::Repeat(x, n) => V::Repeat(Box::new(convert(*x)?), n),
                    V::Array(xs) => V::Array(xs.into_iter().map(convert).collect::<Eval<_>>()?),
                    _ => return Err(self.error(span, "expected a constant array")),
                };
                Ok((array, want.clone()))
            }
            _ => Err(self.error(
                span,
                format!(
                    "constant type mismatch: expected {}, found {}",
                    want.display(),
                    ty.display()
                ),
            )),
        }
    }
}

fn narrow(i: i128, ty: &Type) -> i128 {
    let Type::Int { bits, signed } = *ty else {
        return i;
    };
    // Concrete integers have at most 64 bits. Keep unsigned values positive in
    // i128 so signed and unsigned division, comparisons and right shift agree.
    let shift = 128 - bits;
    if signed {
        (i << shift) >> shift
    } else {
        ((i as u128) << shift >> shift) as i128
    }
}

fn int(i: i128, ty: Type) -> Value {
    (V::Int(narrow(i, &ty)), ty)
}

fn float(f: f64, ty: Type) -> Value {
    (
        V::Float(if ty == Type::F32 { f as f32 as f64 } else { f }),
        ty,
    )
}

fn boolean(b: bool) -> Value {
    (V::Bool(b), Type::Bool)
}

impl<'a> Evaluator<'a> {
    fn value(&mut self, e: &'a Expr, locals: &mut Locals<'a>) -> Eval<Value> {
        self.typed(e, locals, None)
    }

    fn typed(&mut self, e: &'a Expr, locals: &mut Locals<'a>, want: Option<&Type>) -> Eval<Value> {
        let value = self
            .expr(e, locals, want)?
            .ok_or_else(|| self.error(e.span, "expected a constant value, found ()"))?;
        match want {
            Some(ty) => self.coerce(value, ty, e.span),
            None => Ok(value),
        }
    }

    fn integer(&mut self, e: &'a Expr, locals: &mut Locals<'a>) -> Eval<i128> {
        match self.value(e, locals)? {
            (V::Int(i), _) => Ok(i),
            (_, ty) => Err(self.error(
                e.span,
                format!("expected an integer, found {}", ty.display()),
            )),
        }
    }

    fn condition(&mut self, e: &'a Expr, locals: &mut Locals<'a>) -> Eval<bool> {
        match self.value(e, locals)? {
            (V::Bool(b), _) => Ok(b),
            (_, ty) => Err(self.error(e.span, format!("expected bool, found {}", ty.display()))),
        }
    }

    fn expr(
        &mut self,
        e: &'a Expr,
        locals: &mut Locals<'a>,
        want: Option<&Type>,
    ) -> Eval<Option<Value>> {
        self.spend(e.span, 1)?;
        self.nested(e.span, |ev| ev.eval_expr(e, locals, want))
    }

    fn eval_expr(
        &mut self,
        e: &'a Expr,
        locals: &mut Locals<'a>,
        want: Option<&Type>,
    ) -> Eval<Option<Value>> {
        let span = e.span;
        let value = match &e.kind {
            E::Lit(lit) => self.literal(lit, span, want)?,
            E::Ident(name) => self.read(name, None, locals, span)?,
            E::Path(path) => self.read(&path.join("::"), None, locals, span)?,
            E::ArrayLit(items) => {
                let mut elem = match want {
                    Some(Type::Array { elem, .. }) => Some((**elem).clone()),
                    _ => None,
                };
                let mut values = Vec::new();
                for item in items {
                    let (v, ty) = self.typed(item, locals, elem.as_ref())?;
                    elem = Some(ty);
                    values.push(v);
                }
                let elem = elem.ok_or_else(|| {
                    self.error(span, "cannot infer the element type of an empty array")
                })?;
                let ty = Type::Array {
                    elem: Box::new(elem),
                    len: items.len(),
                };
                (V::Array(values), ty)
            }
            E::ArrayRepeat { value, len } => {
                let elem = match want {
                    Some(Type::Array { elem, .. }) => Some(elem.as_ref()),
                    _ => None,
                };
                let (v, ty) = self.typed(value, locals, elem)?;
                let n = self.array_len(len, locals)?;
                (
                    V::Repeat(Box::new(v), n),
                    Type::Array {
                        elem: Box::new(ty),
                        len: n,
                    },
                )
            }
            E::Index { base, index } => {
                if let E::Ident(name) = &base.kind {
                    let i = self.integer(index, locals)?;
                    self.read(name, Some(i), locals, span)?
                } else {
                    let base = self.value(base, locals)?;
                    let i = self.integer(index, locals)?;
                    self.index(&base, i, span)?
                }
            }
            E::Unary { op, expr } => {
                let (v, ty) = self.value(expr, locals)?;
                match (op, v) {
                    (a::UnaryOp::Not, V::Bool(b)) => boolean(!b),
                    (a::UnaryOp::BitNot, V::Int(i)) => int(!i, ty),
                    (a::UnaryOp::Neg, V::Int(i)) => int(i.wrapping_neg(), ty),
                    (a::UnaryOp::Neg, V::Float(f)) => float(-f, ty),
                    _ => {
                        return Err(self.error(
                            span,
                            format!("invalid constant unary operator for {}", ty.display()),
                        ))
                    }
                }
            }
            E::Binary {
                op: a::BinOp::And,
                lhs,
                rhs,
            } => boolean(self.condition(lhs, locals)? && self.condition(rhs, locals)?),
            E::Binary {
                op: a::BinOp::Or,
                lhs,
                rhs,
            } => boolean(self.condition(lhs, locals)? || self.condition(rhs, locals)?),
            E::Binary { op, lhs, rhs } => {
                let op = ast_binop(*op)
                    .ok_or_else(|| self.error(span, "a range requires a `for` loop"))?;
                let left = self.value(lhs, locals)?;
                let right = self.value(rhs, locals)?;
                self.binary(op, left, right, span)?
            }
            E::Cast { expr, ty } => {
                let target = self.ty(ty)?;
                let (v, from) = self.value(expr, locals)?;
                match (v, &target) {
                    (V::Int(i), Type::Int { .. }) => int(i, target),
                    (V::Float(f), Type::Int { bits, signed }) => {
                        // Floating-point casts saturate at the destination width.
                        let bound = 1i128 << (bits - *signed as u16);
                        let min = if *signed { -bound } else { 0 };
                        int((f as i128).clamp(min, bound - 1), target)
                    }
                    (V::Bool(b), Type::Int { .. }) => int(b as i128, target),
                    (V::Int(i), Type::F32) => float(i as f32 as f64, target),
                    (V::Int(i), Type::F64) => float(i as f64, target),
                    (V::Float(f), Type::F32 | Type::F64) => float(f, target),
                    (V::Bool(b), Type::F32 | Type::F64) => float(b as u8 as f64, target),
                    (V::Int(i), Type::Bool) => boolean(i != 0),
                    (V::Float(f), Type::Bool) => boolean(f != 0.0),
                    (V::Bool(b), Type::Bool) => boolean(b),
                    _ => {
                        return Err(self.error(
                            span,
                            format!("cannot cast {} to {}", from.display(), target.display()),
                        ))
                    }
                }
            }
            E::Assign { op, lhs, rhs } => self.assign(*op, lhs, rhs, locals)?,
            E::Call { callee, args } => return self.call(callee, args, locals),
            E::Block(block) => return self.block(block, locals, want),
            E::If { cond, then, els } => {
                if self.condition(cond, locals)? {
                    if els.is_some() {
                        return self.block(then, locals, want);
                    }
                    self.block(then, locals, None)?;
                    return Ok(None);
                } else if let Some(els) = els {
                    return self.expr(els, locals, want);
                } else {
                    return Ok(None);
                }
            }
            E::While { .. } | E::For { .. } | E::Loop(_) => return self.run_loop(e, locals),
            E::Unit => return Ok(None),
            E::Field { .. } | E::StructLit { .. } => {
                return Err(self.error(span, "structs are unsupported in constants"))
            }
        };
        Ok(Some(value))
    }

    fn literal(&self, lit: &Lit, span: Span, want: Option<&Type>) -> Eval<Value> {
        Ok(match lit {
            Lit::Int(text) => {
                let i = parse_int_lit(text)
                    .filter(|&i| i <= u64::MAX as i128)
                    .ok_or_else(|| {
                        self.error(span, format!("integer literal `{text}` out of range"))
                    })?;
                int(
                    i,
                    want.filter(|t| t.is_int())
                        .cloned()
                        .unwrap_or_else(Type::i64),
                )
            }
            Lit::Char(v) => int(*v as i128, Type::i64()),
            Lit::Bool(b) => boolean(*b),
            Lit::Float(text) => {
                let f = text
                    .replace('_', "")
                    .parse::<f64>()
                    .ok()
                    .filter(|f| f.is_finite())
                    .ok_or_else(|| {
                        self.error(span, format!("float literal `{text}` out of range"))
                    })?;
                float(
                    f,
                    want.filter(|t| t.is_float()).cloned().unwrap_or(Type::F64),
                )
            }
            Lit::Str(s) if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') => {
                (V::Str(decode_str(s)), Type::Str)
            }
            Lit::Str(_) => return Err(self.error(span, "malformed string literal")),
        })
    }

    fn binary(&self, op: HBin, left: Value, right: Value, span: Span) -> Eval<Value> {
        use HBin::*;
        let (l, lt) = left;
        let (r, rt) = right;
        let invalid = || {
            self.error(
                span,
                format!(
                    "invalid operands for `{}`: {} and {}",
                    op.symbol(),
                    lt.display(),
                    rt.display()
                ),
            )
        };
        match (l, r) {
            (V::Int(a), V::Int(b)) => {
                let ty = unify_int(&lt, &rt).ok_or_else(invalid)?;
                let a = narrow(a, &ty);
                let b = narrow(b, &ty);
                let result = match op {
                    Add => a.wrapping_add(b),
                    Sub => a.wrapping_sub(b),
                    Mul => a.wrapping_mul(b),
                    Div | Rem if b == 0 => {
                        return Err(self.error(span, "constant division or remainder by zero"))
                    }
                    Div => a.wrapping_div(b),
                    Rem => a.wrapping_rem(b),
                    BitAnd => a & b,
                    BitOr => a | b,
                    BitXor => a ^ b,
                    Shl | Shr => {
                        let Type::Int { bits, .. } = ty else {
                            return Err(invalid());
                        };
                        let count = b as u32 % u32::from(bits);
                        if op == Shl {
                            a.wrapping_shl(count)
                        } else {
                            a.wrapping_shr(count)
                        }
                    }
                    _ => return compare(op, a, b).ok_or_else(invalid),
                };
                Ok(int(result, ty))
            }
            (V::Float(a), V::Float(b)) => {
                let ty = unify_float(&lt, &rt).ok_or_else(invalid)?;
                let result = match op {
                    Add => a + b,
                    Sub => a - b,
                    Mul => a * b,
                    Div if b == 0.0 => return Err(self.error(span, "constant division by zero")),
                    Div => a / b,
                    _ => return compare(op, a, b).ok_or_else(invalid),
                };
                Ok(float(result, ty))
            }
            (V::Str(a), V::Str(b)) if op == Add => Ok((V::Str(a + &b), Type::Str)),
            (V::Bool(a), V::Bool(b)) if matches!(op, Eq | Ne) => {
                compare(op, a, b).ok_or_else(invalid)
            }
            (V::Str(a), V::Str(b)) if matches!(op, Eq | Ne) => {
                compare(op, a, b).ok_or_else(invalid)
            }
            _ => Err(invalid()),
        }
    }
}

fn compare<T: PartialOrd>(op: HBin, a: T, b: T) -> Option<Value> {
    Some(boolean(match op {
        HBin::Eq => a == b,
        HBin::Ne => a != b,
        HBin::Lt => a < b,
        HBin::Le => a <= b,
        HBin::Gt => a > b,
        HBin::Ge => a >= b,
        _ => return None,
    }))
}

// Count storage that will actually be copied, not the logical length of a
// repeat. This bounds nested repeats of arrays and growing strings as well.
fn copy_cost(v: &V) -> usize {
    match v {
        V::Array(xs) => xs
            .iter()
            .fold(1usize, |n, x| n.saturating_add(copy_cost(x))),
        V::Repeat(x, _) => 1usize.saturating_add(copy_cost(x)),
        V::Str(s) => 1 + s.len() / std::mem::size_of::<V>(),
        _ => 1,
    }
}

impl<'a> Evaluator<'a> {
    fn read(
        &mut self,
        name: &str,
        index: Option<i128>,
        locals: &Locals<'a>,
        span: Span,
    ) -> Eval<Value> {
        let value = if let Some(local) = locals.bindings.iter().rev().find(|l| l.name == name) {
            &local.value
        } else {
            if self.statics.contains(name) {
                return Err(self.error(
                    span,
                    format!("constant cannot read mutable static `{name}`"),
                ));
            }
            self.resolve(name, span)?;
            self.values
                .get(name)
                .ok_or_else(|| self.error(span, format!("invalid constant `{name}`")))?
        };
        // A single table lookup should not copy the whole table.
        let result = match index {
            Some(i) => self.index(value, i, span)?,
            None => value.clone(),
        };
        self.spend(span, copy_cost(&result.0))?;
        Ok(result)
    }

    fn index(&self, (v, ty): &Value, index: i128, span: Span) -> Eval<Value> {
        let bounds = || self.error(span, format!("constant index {index} out of bounds"));
        let i = usize::try_from(index).map_err(|_| bounds())?;
        match (v, ty) {
            (V::Array(xs), Type::Array { elem, .. }) => {
                Ok((xs.get(i).ok_or_else(bounds)?.clone(), (**elem).clone()))
            }
            (V::Repeat(x, n), Type::Array { elem, .. }) => {
                if i >= *n {
                    return Err(bounds());
                }
                Ok(((**x).clone(), (**elem).clone()))
            }
            (V::Str(s), _) => Ok(int(
                *s.as_bytes().get(i).ok_or_else(bounds)? as i128,
                Type::i64(),
            )),
            _ => Err(self.error(span, format!("cannot index {}", ty.display()))),
        }
    }

    fn assign(
        &mut self,
        op: a::AssignOp,
        lhs: &'a Expr,
        rhs: &'a Expr,
        locals: &mut Locals<'a>,
    ) -> Eval<Value> {
        let mut base = lhs;
        let mut path = Vec::new();
        while let E::Index { base: inner, index } = &base.kind {
            path.push(index.as_ref());
            base = inner;
        }
        let E::Ident(name) = &base.kind else {
            return Err(self.error(lhs.span, "expected a mutable local assignment target"));
        };
        let Some(id) = locals.bindings.iter().rposition(|l| l.name == name) else {
            return Err(self.error(
                base.span,
                format!("cannot modify non-local `{name}` in a constant"),
            ));
        };
        if !locals.bindings[id].mutable {
            return Err(self.error(
                base.span,
                format!("cannot assign to immutable local `{name}`"),
            ));
        }
        let mut indices = Vec::new();
        let mut ty = locals.bindings[id].value.1.clone();
        for index in path.into_iter().rev() {
            let Type::Array { elem, len } = ty else {
                return Err(self.error(index.span, "indexed assignment requires an array"));
            };
            let i = self.integer(index, locals)?;
            let i = usize::try_from(i)
                .ok()
                .filter(|&n| n < len)
                .ok_or_else(|| {
                    self.error(index.span, format!("constant index {i} out of bounds"))
                })?;
            indices.push(i);
            ty = *elem;
        }
        let mut value = self.typed(rhs, locals, Some(&ty))?;
        let mut slot = &mut locals.bindings[id].value.0;
        for i in indices {
            // Keep repeats compact until the first write to this particular
            // array. Inner dimensions can remain repeats after an outer write.
            if let V::Repeat(x, n) = slot {
                self.spend(lhs.span, n.saturating_mul(copy_cost(x)))?;
                *slot = V::Array(vec![(**x).clone(); *n]);
            }
            let V::Array(xs) = slot else {
                return Err(self.error(lhs.span, "indexed assignment requires an array"));
            };
            slot = xs
                .get_mut(i)
                .ok_or_else(|| self.error(lhs.span, "constant index out of bounds"))?;
        }
        if op != a::AssignOp::Set {
            value = self.binary(ast_assignop(op), (slot.clone(), ty), value, lhs.span)?;
        }
        self.spend(lhs.span, copy_cost(&value.0))?;
        *slot = value.0.clone();
        Ok(value)
    }

    fn block(
        &mut self,
        block: &'a a::Block,
        locals: &mut Locals<'a>,
        want: Option<&Type>,
    ) -> Eval<Option<Value>> {
        self.spend(block.span, 1)?;
        let start = locals.bindings.len();
        let result = (|| {
            for stmt in &block.stmts {
                match &stmt.kind {
                    StmtKind::Let {
                        name,
                        ty,
                        init,
                        mutable,
                    } => {
                        let ty = ty.as_ref().map(|ty| self.ty(ty)).transpose()?;
                        let value = match init {
                            Some(e) => self.typed(e, locals, ty.as_ref())?,
                            None => {
                                let ty = ty.ok_or_else(|| {
                                    self.error(stmt.span, "expected a type or initializer")
                                })?;
                                let zero = zero(&ty).ok_or_else(|| {
                                    self.error(stmt.span, "unsupported local constant type")
                                })?;
                                (zero, ty)
                            }
                        };
                        locals.bindings.push(Local {
                            name,
                            value,
                            mutable: *mutable,
                        });
                    }
                    StmtKind::Expr(e) => {
                        self.expr(e, locals, None)?;
                    }
                    StmtKind::Return(e) => {
                        let ty = locals.return_ty.clone();
                        let value = match e {
                            Some(e) => self.expr(e, locals, ty.as_ref())?,
                            None => None,
                        };
                        return Err(Exit::Return(stmt.span, value));
                    }
                    StmtKind::Break => return Err(Exit::Break(stmt.span)),
                    StmtKind::Continue => return Err(Exit::Continue(stmt.span)),
                }
            }
            match &block.tail {
                Some(tail) => self.expr(tail, locals, want),
                None => Ok(None),
            }
        })();
        locals.bindings.truncate(start);
        result
    }

    fn run_loop(&mut self, e: &'a Expr, locals: &mut Locals<'a>) -> Eval<Option<Value>> {
        let (body, cond, mut range) = match &e.kind {
            E::While { cond, body } => (body, Some(cond), None),
            E::Loop(body) => (body, None, None),
            E::For { name, iter, body } => {
                let E::Binary {
                    op: a::BinOp::Range,
                    lhs,
                    rhs,
                } = &iter.kind
                else {
                    return Err(self.error(iter.span, "constant `for` requires a range `lo..hi`"));
                };
                let lo = self.integer(lhs, locals)?;
                let hi = self.integer(rhs, locals)?;
                (body, None, Some((name.as_str(), lo..hi)))
            }
            _ => return Err(self.error(e.span, "expected a loop")),
        };
        loop {
            if let Some(test) = cond {
                if !self.condition(test, locals)? {
                    break;
                }
            }
            if let Some((name, iter)) = &mut range {
                let Some(i) = iter.next() else { break };
                locals.bindings.push(Local {
                    name,
                    mutable: false,
                    value: int(i, Type::i64()),
                });
            }
            let result = self.block(body, locals, None);
            if range.is_some() {
                locals.bindings.pop();
            }
            match result {
                Ok(_) | Err(Exit::Continue(_)) => {}
                Err(Exit::Break(_)) => break,
                Err(other) => return Err(other),
            }
        }
        Ok(None)
    }
}

fn zero(ty: &Type) -> Option<V> {
    Some(match ty {
        Type::Int { .. } => V::Int(0),
        Type::F32 | Type::F64 => V::Float(0.0),
        Type::Bool => V::Bool(false),
        Type::Str => V::Str(String::new()),
        Type::Array { elem, len } => V::Repeat(Box::new(zero(elem)?), *len),
        _ => return None,
    })
}

impl<'a> Evaluator<'a> {
    fn call(
        &mut self,
        callee: &'a Expr,
        args: &'a [Expr],
        locals: &mut Locals<'a>,
    ) -> Eval<Option<Value>> {
        let span = callee.span;
        let E::Ident(name) = &callee.kind else {
            return Err(self.error(span, "expected a const fn name"));
        };
        let arity = |n| format!("`{name}` expects {n} argument(s), found {}", args.len());
        if let Some((params, ret)) = builtin_signature(name) {
            if params.len() != args.len() {
                return Err(self.error(span, arity(params.len())));
            }
            let mut values = Vec::new();
            for (arg, ty) in args.iter().zip(params) {
                if name == "len" {
                    let value = self.value(arg, locals)?;
                    if let Type::Array { len, .. } = value.1 {
                        return Ok(Some(int(len as i128, Type::i64())));
                    }
                    values.push(self.coerce(value, &ty, arg.span)?.0);
                } else {
                    values.push(self.typed(arg, locals, Some(&ty))?.0);
                }
            }
            let value = self.builtin(name, &values, span)?;
            return Ok(Some((value, ret)));
        }

        let Some(&(index, f)) = self.functions.get(name.as_str()) else {
            return Err(self.error(span, format!("`{name}` is not a const fn")));
        };
        if args.len() != f.params.len() {
            return Err(self.error(span, arity(f.params.len())));
        }
        // Evaluate arguments in the caller, then enter an isolated frame. No
        // references to caller locals are visible inside the callee.
        let mut frame = Locals::default();
        for (param, arg) in f.params.iter().zip(args) {
            let caller = self.item_index.replace(index);
            let ty = self.ty(&param.ty);
            self.item_index = caller;
            let value = self.typed(arg, locals, Some(&ty?))?;
            frame.bindings.push(Local {
                name: &param.name,
                mutable: true,
                value,
            });
        }
        let caller = self.item_index.replace(index);
        let result = self.invoke(f, &mut frame).map_err(|e| self.escaped(e));
        self.item_index = caller;
        result
    }

    fn invoke(&mut self, f: &'a a::FnDef, frame: &mut Locals<'a>) -> Eval<Option<Value>> {
        let ret = f.ret.as_ref().map(|ty| self.ty(ty)).transpose()?;
        frame.return_ty = ret.clone();
        let (value, span) = match self.block(&f.body, frame, ret.as_ref()) {
            Ok(v) => (v, f.body.span),
            Err(Exit::Return(span, v)) => (v, span),
            Err(other) => return Err(other),
        };
        match (value, ret) {
            (Some(v), Some(ty)) => self.coerce(v, &ty, span).map(Some),
            (None, None) => Ok(None),
            (None, Some(t)) => Err(self.error(
                span,
                format!("const fn `{}` must return {}", f.name, t.display()),
            )),
            (Some(_), None) => {
                Err(self.error(span, format!("const fn `{}` has no return type", f.name)))
            }
        }
    }

    fn builtin(&self, name: &str, args: &[V], span: Span) -> Eval<V> {
        use V::{Int, Str};
        Ok(match (name, args) {
            ("popcount", [Int(x)]) => Int((*x as u64).count_ones() as i128),
            ("ctz", [Int(x)]) => Int((*x as u64).trailing_zeros() as i128),
            ("clz", [Int(x)]) => Int((*x as u64).leading_zeros() as i128),
            ("rotl", [Int(x), Int(n)]) => Int((*x as u64).rotate_left(*n as u32) as i128),
            ("rotr", [Int(x), Int(n)]) => Int((*x as u64).rotate_right(*n as u32) as i128),
            ("pext", [Int(x), Int(mask)]) | ("btable_index", [Int(x), Int(mask), _]) => {
                let bits = permute_bits(*x as u64, *mask as u64, false);
                Int(if name == "btable_index" {
                    bits as i64 as i128
                } else {
                    bits as i128
                })
            }
            ("pdep", [Int(x), Int(mask)]) => {
                Int(permute_bits(*x as u64, *mask as u64, true) as i128)
            }
            ("clmul", [Int(x), Int(y)]) => {
                let mut result = 0;
                let mut y = *y as u64;
                while y != 0 {
                    result ^= (*x as u64) << y.trailing_zeros();
                    y &= y - 1;
                }
                Int(result as i128)
            }
            ("len", [Str(s)]) => Int(s.len() as i128),
            ("str_eq", [Str(a), Str(b)]) => V::Bool(a == b),
            ("int_str", [Int(i)]) => Str(i.to_string()),
            ("concat", [Str(a), Str(b)]) => Str(format!("{a}{b}")),
            ("substr", [Str(s), Int(start), Int(len)]) => {
                let start = (*start).clamp(0, s.len() as i128) as usize;
                let len = (*len).clamp(0, (s.len() - start) as i128) as usize;
                let part = s.get(start..start + len).ok_or_else(|| {
                    self.error(span, "constant substring splits a UTF-8 character")
                })?;
                Str(part.to_owned())
            }
            _ => {
                return Err(self.error(
                    span,
                    format!("`{name}` is not allowed in a constant or const fn"),
                ))
            }
        })
    }
}

/// Software extract/deposit for the same occupancy masks as the backends.
fn permute_bits(x: u64, mut mask: u64, deposit: bool) -> u64 {
    let mut result = 0;
    let mut packed = 1;
    while mask != 0 {
        let bit = mask & mask.wrapping_neg();
        let (from, to) = if deposit {
            (packed, bit)
        } else {
            (bit, packed)
        };
        if x & from != 0 {
            result |= to;
        }
        packed <<= 1;
        mask &= mask - 1;
    }
    result
}
