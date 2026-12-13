//! Lower checked Tessera programs to standalone Rust 2021 source.

use std::collections::HashSet;
use std::fmt::Write;

use tessera_check::{
    Block, ConstValue, Expr, ExprKind, Func, HBin, HUn, Place, Program, StmtKind, StructDef, Type,
};

fn rust_type(ty: &Type) -> String {
    match ty {
        Type::Str => "rt::Str".into(),
        Type::Struct(name) => format!("T_{name}"),
        Type::Array { elem, len } => format!("[{}; {len}]", rust_type(elem)),
        _ => ty.display(),
    }
}

fn int_literal(value: i128, ty: &Type) -> String {
    // Accept the entire literal range before truncating to Tessera's width.
    format!("({value}i128 as {})", rust_type(ty))
}

fn float_literal(value: f64, ty: &Type) -> String {
    let literal = if value.is_finite() {
        format!("{value:?}f64")
    } else {
        format!("f64::from_bits({})", value.to_bits())
    };
    if *ty == Type::F32 {
        format!("({literal} as f32)")
    } else {
        literal
    }
}

fn str_literal(value: &str) -> String {
    let mut out = String::from("rt::lit(b\"");
    out.extend(
        value
            .bytes()
            .flat_map(std::ascii::escape_default)
            .map(char::from),
    );
    out.push_str("\")");
    out
}

fn same_literal(a: &Expr, b: &Expr) -> bool {
    use ExprKind::*;
    match (&a.kind, &b.kind) {
        (IntLit(a), IntLit(b)) => a == b,
        (FloatLit(a), FloatLit(b)) => a.to_bits() == b.to_bits(),
        (BoolLit(a), BoolLit(b)) => a == b,
        (Str(a), Str(b)) => a == b,
        _ => false,
    }
}

fn constant(value: &ConstValue, ty: &Type) -> String {
    match (value, ty) {
        (ConstValue::Int(v), _) => int_literal(*v, ty),
        (ConstValue::Float(v), _) => float_literal(*v, ty),
        (ConstValue::Bool(v), _) => v.to_string(),
        (ConstValue::Str(s), _) => str_literal(s),
        (ConstValue::Array(items), Type::Array { elem, .. }) => {
            let mut out = String::from("[");
            for item in items {
                write!(out, "{}, ", constant(item, elem)).unwrap();
            }
            out.push(']');
            out
        }
        (ConstValue::Repeat(item, n), Type::Array { elem, .. }) => {
            // Inline const also supports repeated non-Copy values such as Str.
            format!("[const {{ {} }}; {n}]", constant(item, elem))
        }
        _ => unreachable!("array initializer for a non-array global"),
    }
}

fn zero(ty: &Type) -> String {
    // Default isn't implemented for arrays of arbitrary length.
    match ty {
        Type::Array { elem, .. } => format!("std::array::from_fn(|_| {})", zero(elem)),
        _ => "Default::default()".into(),
    }
}

fn cast(value: String, from: &Type, to: &Type) -> String {
    match (from, to) {
        _ if from == to => value,
        (Type::F32 | Type::F64, Type::Bool) => format!("({value} != 0.0)"),
        (_, Type::Bool) => format!("({value} != 0)"),
        (Type::Bool, Type::F32 | Type::F64) => format!("({value} as u8 as {})", rust_type(to)),
        _ => format!("({value} as {})", rust_type(to)),
    }
}

fn binary(op: HBin, ty: &Type, lhs: String, rhs: String) -> String {
    use HBin::*;
    match op {
        Add if ty.is_int() => format!("({lhs}).wrapping_add({rhs})"),
        Sub if ty.is_int() => format!("({lhs}).wrapping_sub({rhs})"),
        Mul if ty.is_int() => format!("({lhs}).wrapping_mul({rhs})"),
        Div if ty.is_int() => format!("({lhs}).wrapping_div({rhs})"),
        Rem if ty.is_int() => format!("({lhs}).wrapping_rem({rhs})"),
        Shl => format!("({lhs}).wrapping_shl({rhs} as u32)"),
        Shr => format!("({lhs}).wrapping_shr({rhs} as u32)"),
        // Comparisons can otherwise borrow an aggregate while rhs mutates it.
        Eq | Ne if matches!(ty, Type::Array { .. } | Type::Struct(_)) => {
            format!("({{ {lhs} }} {} {rhs})", op.symbol())
        }
        _ => format!("({lhs} {} {rhs})", op.symbol()),
    }
}

struct Emitter<'a> {
    prog: &'a Program,
    functions: HashSet<&'a str>,
    locals: &'a [Type],
}

impl<'a> Emitter<'a> {
    fn is_copy(&self, ty: &Type) -> bool {
        match ty {
            Type::Str => false,
            Type::Array { elem, .. } => self.is_copy(elem),
            Type::Struct(name) => {
                let def = self.prog.structs.iter().find(|s| &s.name == name).unwrap();
                def.fields.iter().all(|(_, ty)| self.is_copy(ty))
            }
            _ => true,
        }
    }

    fn emit_struct(&self, out: &mut String, def: &StructDef) {
        let copy = if def.fields.iter().all(|(_, ty)| self.is_copy(ty)) {
            ", Copy"
        } else {
            ""
        };
        writeln!(
            out,
            "#[derive(Clone, PartialEq{copy})]\nstruct T_{} {{",
            def.name
        )
        .unwrap();
        for (field, ty) in &def.fields {
            writeln!(out, "    m_{field}: {},", rust_type(ty)).unwrap();
        }
        writeln!(out, "}}\nimpl Default for T_{} {{", def.name).unwrap();
        out.push_str("    fn default() -> Self { Self {\n");
        for (field, ty) in &def.fields {
            writeln!(out, "        m_{field}: {},", zero(ty)).unwrap();
        }
        out.push_str("    } }\n}\n\n");
    }

    fn emit_globals(&self, out: &mut String) {
        if self.prog.globals.is_empty() {
            return;
        }
        // Keep each table in its own static so zero-filled tables occupy BSS,
        // even when other globals have nonzero initializers. Only main locks.
        for (name, ty, init) in &self.prog.globals {
            if matches!(ty, Type::Array { .. }) {
                writeln!(
                    out,
                    "static TABLE_{name}: std::sync::Mutex<{}> = std::sync::Mutex::new({});",
                    rust_type(ty),
                    constant(init, ty)
                )
                .unwrap();
            }
        }
        out.push_str("struct Globals<'a> {\n");
        for (name, ty, _) in &self.prog.globals {
            writeln!(out, "    g_{name}: &'a mut {},", rust_type(ty)).unwrap();
        }
        out.push_str("}\n\n");
    }

    fn emit_main(&self, out: &mut String) {
        out.push_str("fn main() {\n");
        if let Some(main) = self.prog.funcs.iter().find(|f| f.name == "main") {
            let state = if self.prog.globals.is_empty() {
                ""
            } else {
                out.push_str("    let g = &mut Globals {\n");
                for (name, ty, init) in &self.prog.globals {
                    let value = if matches!(ty, Type::Array { .. }) {
                        format!("*TABLE_{name}.lock().unwrap()")
                    } else {
                        constant(init, ty)
                    };
                    writeln!(out, "        g_{name}: &mut {value},").unwrap();
                }
                out.push_str("    };\n");
                "g"
            };
            if main.ret.is_int() {
                writeln!(out, "    let code = f_main({state}) as i32;").unwrap();
                out.push_str("    rt::flush();\n    std::process::exit(code);\n");
            } else {
                writeln!(out, "    f_main({state});").unwrap();
            }
        }
        out.push_str("}\n");
    }

    fn emit_func(&mut self, out: &mut String, f: &'a Func) {
        self.locals = &f.local_tys;
        write!(out, "fn f_{}(", f.name).unwrap();
        for (id, ty) in self.locals[..f.arity].iter().enumerate() {
            write!(out, "mut v{id}: {}, ", rust_type(ty)).unwrap();
        }
        if !self.prog.globals.is_empty() {
            out.push_str("g: &mut Globals");
        }
        writeln!(
            out,
            ") -> {} {}\n",
            rust_type(&f.ret),
            self.block(&f.body, 0, f.ret != Type::Unit)
        )
        .unwrap();
    }

    fn block(&self, block: &Block, depth: usize, value: bool) -> String {
        let mut out = String::from("{\n");
        let indent = "    ".repeat(depth + 1);
        for stmt in &block.stmts {
            out.push_str(&indent);
            match &stmt.kind {
                StmtKind::Let { id, init } => {
                    let ty = &self.locals[*id];
                    let init = init
                        .as_ref()
                        .map_or_else(|| zero(ty), |e| self.expr(e, depth + 1));
                    write!(out, "let mut v{id}: {} = {init}", rust_type(ty)).unwrap();
                }
                StmtKind::Expr(e) => out.push_str(&self.discard(e, depth + 1)),
                StmtKind::Return(Some(e)) => {
                    write!(out, "return {}", self.expr(e, depth + 1)).unwrap()
                }
                StmtKind::Return(None) => out.push_str("return"),
                StmtKind::Break => out.push_str("break"),
                StmtKind::Continue => out.push_str("continue"),
            }
            out.push_str(";\n");
        }
        if let Some(tail) = &block.tail {
            if value {
                writeln!(out, "{indent}{}", self.expr(tail, depth + 1)).unwrap();
            } else {
                writeln!(out, "{indent}{};", self.discard(tail, depth + 1)).unwrap();
            }
        }
        out.push_str(&"    ".repeat(depth));
        out.push('}');
        out
    }

    fn discard(&self, e: &Expr, depth: usize) -> String {
        match &e.kind {
            ExprKind::Assign { place, value } => self.assign(place, value, depth, false),
            _ => self.expr(e, depth),
        }
    }

    fn place(&self, p: &Place, depth: usize, indices: &mut Vec<String>) -> String {
        match p {
            Place::Var(id) => format!("v{id}"),
            Place::Global(name) => format!("(*g.g_{name})"),
            Place::Field(base, name) => format!("{}.m_{name}", self.place(base, depth, indices)),
            Place::Index(base, index) => {
                let base = self.place(base, depth, indices);
                let id = indices.len();
                indices.push(self.expr(index, depth));
                format!("{base}[ix{id}]")
            }
        }
    }

    fn assign(&self, place: &Place, value: &Expr, depth: usize, used: bool) -> String {
        let mut indices = Vec::new();
        let dst = self.place(place, depth, &mut indices);
        let mut out = String::from("{ ");
        for (i, index) in indices.iter().enumerate() {
            write!(out, "let ix{i} = {index} as usize; ").unwrap();
        }
        // Evaluate indices before the RHS without borrowing the destination
        // across it. The checker already captures indices of compound writes.
        let rhs = self.expr(value, depth);
        if used {
            let clone = if self.is_copy(&value.ty) {
                ""
            } else {
                ".clone()"
            };
            write!(
                out,
                "let assigned = {rhs}; {dst} = assigned{clone}; assigned }}"
            )
            .unwrap();
        } else if indices.is_empty() {
            return format!("{dst} = {rhs}");
        } else {
            write!(out, "{dst} = {rhs}; }}").unwrap();
        }
        out
    }

    // Keep field/index chains as Rust places. Copy or clone only the final
    // projection, so looking up one element never copies the containing array.
    fn projection(&self, e: &Expr, depth: usize) -> String {
        match &e.kind {
            ExprKind::Var(id) => format!("v{id}"),
            ExprKind::Global(name) => format!("(*g.g_{name})"),
            ExprKind::Field { base, name } => {
                format!("({}).m_{name}", self.projection(base, depth))
            }
            ExprKind::Index { base, index } => format!(
                "({})[{} as usize]",
                self.projection(base, depth),
                self.expr(index, depth)
            ),
            _ => self.expr(e, depth),
        }
    }

    fn expr(&self, e: &Expr, depth: usize) -> String {
        use ExprKind::*;
        match &e.kind {
            IntLit(v) => int_literal(*v, &e.ty),
            FloatLit(v) => float_literal(*v, &e.ty),
            BoolLit(v) => v.to_string(),
            Str(s) => str_literal(s),
            Unit => "()".into(),
            Index { base, index } if base.ty == Type::Str => {
                format!(
                    "rt::byte_at({}, {})",
                    self.expr(base, depth),
                    self.expr(index, depth)
                )
            }
            Var(_) | Global(_) | Field { .. } | Index { .. } => {
                let mut place = self.projection(e, depth);
                if !self.is_copy(&e.ty) {
                    place.push_str(".clone()");
                }
                place
            }
            Binary { op, lhs, rhs } => {
                binary(*op, &lhs.ty, self.expr(lhs, depth), self.expr(rhs, depth))
            }
            Unary { op, expr } => {
                let inner = self.expr(expr, depth);
                match op {
                    HUn::Neg if expr.ty.is_int() => format!("({inner}).wrapping_neg()"),
                    HUn::Neg => format!("(-{inner})"),
                    HUn::Not | HUn::BitNot => format!("(!{inner})"),
                }
            }
            Cast { expr, ty } => cast(self.expr(expr, depth), &expr.ty, ty),
            Assign { place, value } => self.assign(place, value, depth, true),
            Call { func, args } => {
                // Reborrow globals last, after all argument expressions (which
                // can call other functions that mutate the same globals).
                let mut args: Vec<_> = args.iter().map(|a| self.expr(a, depth)).collect();
                if self.functions.contains(func.as_str()) {
                    if !self.prog.globals.is_empty() {
                        args.push("g".into());
                    }
                    format!("f_{func}({})", args.join(", "))
                } else {
                    format!("rt::{func}({})", args.join(", "))
                }
            }
            ArrayInit(items) => {
                // Local [value; n] arrives expanded. Compact only literals so
                // side effects in other element expressions still run in order.
                if let [first, rest @ ..] = items.as_slice() {
                    if !rest.is_empty() && rest.iter().all(|x| same_literal(first, x)) {
                        return format!(
                            "[const {{ {} }}; {}]",
                            self.expr(first, depth),
                            items.len()
                        );
                    }
                }
                let mut out = String::from("[");
                for item in items {
                    write!(out, "{}, ", self.expr(item, depth)).unwrap();
                }
                out.push(']');
                out
            }
            StructInit { name, fields } => {
                let mut out = format!("T_{name} {{ ");
                for (field, value) in fields {
                    write!(out, "m_{field}: {}, ", self.expr(value, depth)).unwrap();
                }
                out.push('}');
                out
            }
            Block(b) => self.block(b, depth, e.ty != Type::Unit),
            If { cond, then, els } => {
                let value = e.ty != Type::Unit;
                let mut out = format!(
                    "if ({}) {}",
                    self.expr(cond, depth),
                    self.block(then, depth, value)
                );
                if let Some(els) = els {
                    write!(out, " else {}", self.block(els, depth, value)).unwrap();
                }
                out
            }
            While { cond, body } => format!(
                "while ({}) {}",
                self.expr(cond, depth),
                self.block(body, depth, false)
            ),
            Loop(body) => format!("loop {}", self.block(body, depth, false)),
            For { id, lo, hi, body } => format!(
                "for mut v{id} in ({})..({}) {}",
                self.expr(lo, depth),
                self.expr(hi, depth),
                self.block(body, depth, false)
            ),
        }
    }
}

/// Emit a complete Rust 2021 program, including the standard library adapters.
pub fn emit_rust(prog: &Program) -> String {
    let mut out = String::from(concat!(
        "// Generated by tesserac.\n",
        "#![allow(unused, nonstandard_style, while_true, unused_comparisons, unconditional_panic)]\n",
        "mod rt {\n",
        include_str!("runtime.rs"),
        "\nmod service {\n",
        include_str!("../../tessera_vm/src/service_runtime.rs"),
        "\n}\n}\n\n",
    ));
    let mut emitter = Emitter {
        prog,
        functions: prog.funcs.iter().map(|f| f.name.as_str()).collect(),
        locals: &[],
    };
    for def in &prog.structs {
        emitter.emit_struct(&mut out, def);
    }
    emitter.emit_globals(&mut out);
    for func in &prog.funcs {
        emitter.emit_func(&mut out, func);
    }
    emitter.emit_main(&mut out);
    out
}
