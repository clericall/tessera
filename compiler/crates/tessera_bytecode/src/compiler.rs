use crate::{Access, Function, Op, Root, Step};
use tessera_check::{Block, Expr, ExprKind, Func, HBin, Place, Program, StmtKind, Type};

pub(super) fn lower(program: &Program) -> Result<Vec<Function>, String> {
    program
        .funcs
        .iter()
        .map(|func| {
            let mut c = Compiler {
                program,
                func,
                locals: func.local_tys.clone(),
                code: Vec::new(),
                depth: 0,
                loops: Vec::new(),
            };
            c.block(&func.body, func.ret != Type::Unit)?;
            if func.ret == Type::Unit {
                c.emit(Op::Int(0));
            }
            c.emit(Op::Return);
            Ok(Function {
                name: func.name.clone(),
                arity: func.arity,
                locals: c.locals,
                code: c.code,
            })
        })
        .collect()
}

struct Loop {
    depth: usize,
    breaks: Vec<usize>,
    continues: Vec<usize>,
}

struct Compiler<'a> {
    program: &'a Program,
    func: &'a Func,
    locals: Vec<Type>,
    code: Vec<Op>,
    depth: usize,
    loops: Vec<Loop>,
}

impl<'a> Compiler<'a> {
    fn emit(&mut self, op: Op) {
        let (take, give) = op.effect();
        self.depth = self.depth - take + give;
        self.code.push(op);
    }

    fn branch(&mut self, op: Op) -> usize {
        let site = self.code.len();
        self.emit(op);
        site
    }

    fn patch(&mut self, site: usize, target: usize) {
        match &mut self.code[site] {
            Op::Jump(pc) | Op::JumpIf(_, pc) => *pc = target,
            _ => unreachable!("only branches have fixups"),
        }
    }

    fn block(&mut self, block: &Block, keep: bool) -> Result<(), String> {
        for stmt in &block.stmts {
            match &stmt.kind {
                StmtKind::Let { id, init: Some(e) } => {
                    self.expr(e)?;
                    self.store_local(*id);
                }
                StmtKind::Let { id, init: None } => self.emit(Op::ZeroLocal(*id)),
                StmtKind::Expr(e) => self.discard(e)?,
                StmtKind::Return(value) => {
                    if let Some(e) = value {
                        self.expr(e)?;
                    } else {
                        self.emit(Op::Int(0));
                    }
                    self.emit(Op::Return);
                }
                StmtKind::Break | StmtKind::Continue => {
                    let Some(ctx) = self.loops.last_mut() else {
                        return Err("break or continue outside a loop".into());
                    };
                    // A jump out of a block expression can leave partial call
                    // arguments or arithmetic operands above the loop's base.
                    for _ in ctx.depth..self.depth {
                        self.code.push(Op::Pop);
                    }
                    if matches!(stmt.kind, StmtKind::Break) {
                        ctx.breaks.push(self.code.len());
                    } else {
                        ctx.continues.push(self.code.len());
                    }
                    self.code.push(Op::Jump(0));
                }
            }
        }
        match (&block.tail, keep) {
            (Some(e), true) => self.expr(e)?,
            (Some(e), false) => self.discard(e)?,
            (None, true) => self.emit(Op::Int(0)),
            (None, false) => {}
        }
        Ok(())
    }

    fn discard(&mut self, expr: &Expr) -> Result<(), String> {
        if let ExprKind::Assign { place, value } = &expr.kind {
            self.assign(place, value, false)?;
        } else {
            self.expr(expr)?;
            self.emit(Op::Pop);
        }
        Ok(())
    }

    fn expr(&mut self, e: &Expr) -> Result<(), String> {
        use ExprKind::*;
        match &e.kind {
            IntLit(v) => self.emit(Op::Int(*v as i64)),
            FloatLit(v) => self.emit(Op::Float(*v)),
            BoolLit(v) => self.emit(Op::Bool(*v)),
            Str(s) => self.emit(Op::Str(s.clone())),
            Unit => self.emit(Op::Int(0)),
            Var(_) | Global(_) | Field { .. } | Index { .. } => {
                let access = self.read_path(e)?;
                self.emit(Op::Load(access));
            }
            Assign { place, value } => self.assign(place, value, true)?,
            Binary {
                op: op @ (HBin::And | HBin::Or),
                lhs,
                rhs,
            } => {
                self.expr(lhs)?;
                let short = *op == HBin::Or;
                let skip = self.branch(Op::JumpIf(short, 0));
                self.expr(rhs)?;
                let done = self.branch(Op::Jump(0));
                self.patch(skip, self.code.len());
                self.depth -= 1; // enter the other branch without the RHS
                self.emit(Op::Bool(short));
                self.patch(done, self.code.len());
            }
            Binary { op, lhs, rhs } => {
                self.expr(lhs)?;
                self.expr(rhs)?;
                self.emit(Op::Binary(*op, lhs.ty.clone()));
            }
            Unary { op, expr } => {
                self.expr(expr)?;
                self.emit(Op::Unary(*op));
            }
            Cast { expr, ty } => {
                self.expr(expr)?;
                self.emit(Op::Cast(expr.ty.clone(), ty.clone()));
            }
            Call { func, args } => {
                for arg in args {
                    self.expr(arg)?;
                }
                if let Some(id) = self.program.funcs.iter().position(|f| f.name == *func) {
                    self.emit(Op::Call(id, args.len()));
                } else {
                    self.emit(Op::Builtin(func.clone(), args.len()));
                }
            }
            ArrayInit(items) => {
                for item in items {
                    self.expr(item)?;
                }
                self.emit(Op::Array(items.len()));
            }
            StructInit { name, fields } => {
                let mut order = Vec::new();
                for (field, value) in fields {
                    self.expr(value)?;
                    order.push(self.field(name, field)?.0);
                }
                self.emit(Op::Struct(name.clone(), order));
            }
            Block(b) => self.block(b, true)?,
            If { cond, then, els } => {
                self.expr(cond)?;
                let otherwise = self.branch(Op::JumpIf(false, 0));
                self.block(then, true)?;
                let done = self.branch(Op::Jump(0));
                self.patch(otherwise, self.code.len());
                self.depth -= 1;
                if let Some(b) = els {
                    self.block(b, true)?;
                } else {
                    self.emit(Op::Int(0));
                }
                self.patch(done, self.code.len());
            }
            While { cond, body } => {
                let start = self.code.len();
                self.expr(cond)?;
                let exit = self.branch(Op::JumpIf(false, 0));
                self.loop_body(body, start, None)?;
                self.patch(exit, self.code.len());
                self.emit(Op::Int(0));
            }
            Loop(body) => {
                self.loop_body(body, self.code.len(), None)?;
                self.emit(Op::Int(0));
            }
            For { id, lo, hi, body } => {
                // Evaluate each range bound once. The hidden counter is
                // independent of any writes to the visible iteration variable.
                let counter = self.locals.len();
                let limit = counter + 1;
                self.locals.extend([Type::i64(), Type::i64()]);
                self.expr(lo)?;
                self.store_local(counter);
                self.expr(hi)?;
                self.store_local(limit);
                let start = self.code.len();
                self.load_local(counter);
                self.load_local(limit);
                self.emit(Op::Binary(HBin::Lt, Type::i64()));
                let exit = self.branch(Op::JumpIf(false, 0));
                self.load_local(counter);
                self.store_local(*id);
                self.loop_body(body, start, Some(counter))?;
                self.patch(exit, self.code.len());
                self.emit(Op::Int(0));
            }
        }
        // Coercions can be represented by the expression's type alone.
        if matches!(
            e.ty,
            Type::Int {
                bits: 8 | 16 | 32,
                ..
            } | Type::F32
        ) {
            self.emit(Op::Cast(e.ty.clone(), e.ty.clone()));
        }
        Ok(())
    }

    fn loop_body(
        &mut self,
        body: &Block,
        start: usize,
        counter: Option<usize>,
    ) -> Result<(), String> {
        self.loops.push(Loop {
            depth: self.depth,
            breaks: Vec::new(),
            continues: Vec::new(),
        });
        self.block(body, false)?;
        let ctx = self.loops.pop().unwrap();
        let next = if let Some(id) = counter {
            let increment = self.code.len();
            self.load_local(id);
            self.emit(Op::Int(1));
            self.emit(Op::Binary(HBin::Add, Type::i64()));
            self.store_local(id);
            increment
        } else {
            start
        };
        self.emit(Op::Jump(start));
        for site in ctx.continues {
            self.patch(site, next);
        }
        for site in ctx.breaks {
            self.patch(site, self.code.len());
        }
        Ok(())
    }

    fn load_local(&mut self, id: usize) {
        self.emit(Op::Load(Access::new(Root::Local(id))));
    }

    fn store_local(&mut self, id: usize) {
        self.emit(Op::Store(Access::new(Root::Local(id)), false));
    }

    fn global(&self, name: &str) -> Result<(Access, &'a Type), String> {
        let (i, (_, ty, _)) = self
            .program
            .globals
            .iter()
            .enumerate()
            .find(|(_, (n, _, _))| n == name)
            .ok_or_else(|| format!("unknown global `{name}`"))?;
        Ok((Access::new(Root::Global(i)), ty))
    }

    fn field(&self, name: &str, field: &str) -> Result<(usize, &'a Type), String> {
        let def = self
            .program
            .structs
            .iter()
            .find(|s| s.name == name)
            .ok_or_else(|| format!("unknown struct `{name}`"))?;
        def.fields
            .iter()
            .enumerate()
            .find(|(_, (n, _))| n == field)
            .map(|(i, (_, ty))| (i, ty))
            .ok_or_else(|| format!("unknown field `{name}.{field}`"))
    }

    fn read_path(&mut self, expr: &Expr) -> Result<Access, String> {
        Ok(match &expr.kind {
            ExprKind::Var(id) => Access::new(Root::Local(*id)),
            ExprKind::Global(name) => self.global(name)?.0,
            ExprKind::Field { base, name } => {
                let Type::Struct(s) = &base.ty else {
                    return Err("field on non-struct".into());
                };
                let mut a = self.read_path(base)?;
                a.path.push(Step::Field(self.field(s, name)?.0));
                a
            }
            ExprKind::Index { base, index } => {
                let mut a = self.read_path(base)?;
                self.expr(index)?;
                a.path.push(Step::Index);
                a
            }
            _ => {
                self.expr(expr)?;
                Access::new(Root::Temporary)
            }
        })
    }

    fn assign(&mut self, place: &Place, value: &Expr, keep: bool) -> Result<(), String> {
        let (access, _) = self.write_path(place)?;
        self.expr(value)?;
        self.emit(Op::Store(access, keep));
        Ok(())
    }

    fn write_path(&mut self, place: &Place) -> Result<(Access, &'a Type), String> {
        Ok(match place {
            Place::Var(id) => (
                Access::new(Root::Local(*id)),
                self.func.local_tys.get(*id).ok_or("unknown local")?,
            ),
            Place::Global(name) => self.global(name)?,
            Place::Field(base, name) => {
                let (mut a, ty) = self.write_path(base)?;
                let Type::Struct(s) = ty else {
                    return Err("field on non-struct".into());
                };
                let (id, field_ty) = self.field(s, name)?;
                a.path.push(Step::Field(id));
                (a, field_ty)
            }
            Place::Index(base, index) => {
                let (mut a, ty) = self.write_path(base)?;
                let Type::Array { elem, .. } = ty else {
                    return Err("index on non-array".into());
                };
                self.expr(index)?;
                a.path.push(Step::Index);
                (a, elem)
            }
        })
    }
}
