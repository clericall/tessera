//! TSBC v1 contains magic, a u16 version, a u32 FNV-1a checksum of the payload, then
//! struct, global and function tables. All numbers are little endian. Tables,
//! instruction streams and UTF-8 strings have u32 counts. Branches address
//! instruction ordinals within a function. No host layouts or enum casts.

use crate::{Access, Function, Module, Op, Root, Step, Structs};
use tessera_check::{ConstValue, HBin, HUn, Program, Type};

const MAGIC: &[u8; 4] = b"TSBC";
const VERSION: u16 = 1;
pub(super) const MAX_DEPTH: usize = 64;

// Wire order is independent of the checker's discriminants. Logical AND/OR
// lower to branches and therefore have no binary instruction codes.
const BINARY: &[HBin] = &[
    HBin::Add,
    HBin::Sub,
    HBin::Mul,
    HBin::Div,
    HBin::Rem,
    HBin::Shl,
    HBin::Shr,
    HBin::BitAnd,
    HBin::BitOr,
    HBin::BitXor,
    HBin::Eq,
    HBin::Ne,
    HBin::Lt,
    HBin::Le,
    HBin::Gt,
    HBin::Ge,
];
const UNARY: &[HUn] = &[HUn::Neg, HUn::Not, HUn::BitNot];

fn checksum(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c9dc5, |h, b| {
        (h ^ u32::from(*b)).wrapping_mul(0x01000193)
    })
}

pub(super) fn encode(program: &Program, functions: &[Function]) -> Result<Vec<u8>, String> {
    let mut w = Writer(Vec::new());
    w.0.extend(MAGIC);
    w.0.extend(VERSION.to_le_bytes());
    w.number(0)?;
    w.number(program.structs.len())?;
    for def in &program.structs {
        w.string(&def.name)?;
        w.number(def.fields.len())?;
        for (name, ty) in &def.fields {
            w.string(name)?;
            w.ty(ty, 0)?;
        }
    }
    w.number(program.globals.len())?;
    for (_, ty, value) in &program.globals {
        w.ty(ty, 0)?;
        w.constant(ty, value)?;
    }
    w.number(functions.len())?;
    for f in functions {
        w.string(&f.name)?;
        w.number(f.arity)?;
        w.number(f.locals.len())?;
        for ty in &f.locals {
            w.ty(ty, 0)?;
        }
        w.number(f.code.len())?;
        for op in &f.code {
            w.op(op)?;
        }
    }
    let hash = checksum(&w.0[10..]);
    w.0[6..10].copy_from_slice(&hash.to_le_bytes());
    Ok(w.0)
}

struct Writer(Vec<u8>);

impl Writer {
    fn number(&mut self, n: usize) -> Result<(), String> {
        self.0.extend(
            u32::try_from(n)
                .map_err(|_| "bytecode operand exceeds u32")?
                .to_le_bytes(),
        );
        Ok(())
    }

    fn string(&mut self, s: &str) -> Result<(), String> {
        self.number(s.len())?;
        self.0.extend(s.as_bytes());
        Ok(())
    }

    fn ty(&mut self, ty: &Type, depth: usize) -> Result<(), String> {
        if depth > MAX_DEPTH {
            return Err("type nesting limit exceeded".into());
        }
        match ty {
            Type::Unit => self.0.push(0),
            Type::Bool => self.0.push(1),
            Type::Str => self.0.push(2),
            Type::F32 => self.0.push(3),
            Type::F64 => self.0.push(4),
            Type::Int { bits, signed } => {
                if !matches!(bits, 8 | 16 | 32 | 64) {
                    return Err("unsupported integer width".into());
                }
                self.0.extend([5, *bits as u8, *signed as u8]);
            }
            Type::Array { elem, len } => {
                self.0.push(6);
                self.number(*len)?;
                self.ty(elem, depth + 1)?;
            }
            Type::Struct(name) => {
                self.0.push(7);
                self.string(name)?;
            }
        }
        Ok(())
    }

    // The declared type supplies the scalar tag and the array length. A repeat
    // only stores one element, even for nested arrays.
    fn constant(&mut self, ty: &Type, value: &ConstValue) -> Result<(), String> {
        match (ty, value) {
            (Type::Int { .. }, ConstValue::Int(i)) => self.0.extend(i.to_le_bytes()),
            (Type::F32 | Type::F64, ConstValue::Float(f)) => self.0.extend(f.to_le_bytes()),
            (Type::Bool, ConstValue::Bool(b)) => self.0.push(*b as u8),
            (Type::Str, ConstValue::Str(s)) => self.string(s)?,
            (Type::Array { elem, len }, ConstValue::Array(items)) if *len == items.len() => {
                self.0.push(0);
                for item in items {
                    self.constant(elem, item)?;
                }
            }
            (Type::Array { elem, len }, ConstValue::Repeat(v, n)) if n == len => {
                self.0.push(1);
                self.constant(elem, v)?;
            }
            _ => return Err(format!("initializer does not match {}", ty.display())),
        }
        Ok(())
    }

    fn access(&mut self, a: &Access) -> Result<(), String> {
        match a.root {
            Root::Local(id) => {
                self.0.push(0);
                self.number(id)?;
            }
            Root::Global(id) => {
                self.0.push(1);
                self.number(id)?;
            }
            Root::Temporary => self.0.push(2),
        }
        self.number(a.path.len())?;
        for step in &a.path {
            match step {
                Step::Index => self.0.push(0),
                Step::Field(i) => {
                    self.0.push(1);
                    self.number(*i)?;
                }
            }
        }
        Ok(())
    }

    fn op(&mut self, op: &Op) -> Result<(), String> {
        match op {
            Op::Int(i) => {
                self.0.push(0);
                self.0.extend(i.to_le_bytes());
            }
            Op::Float(f) => {
                self.0.push(1);
                self.0.extend(f.to_le_bytes());
            }
            Op::Bool(b) => self.0.extend([2, *b as u8]),
            Op::Str(s) => {
                self.0.push(3);
                self.string(s)?;
            }
            Op::Load(a) => {
                self.0.push(4);
                self.access(a)?;
            }
            Op::Store(a, keep) => {
                self.0.push(if *keep { 12 } else { 5 });
                self.access(a)?;
            }
            Op::ZeroLocal(id) => {
                self.0.push(6);
                self.number(*id)?;
            }
            Op::Array(n) => {
                self.0.push(7);
                self.number(*n)?;
            }
            Op::Struct(name, order) => {
                self.0.push(8);
                self.string(name)?;
                self.number(order.len())?;
                for id in order {
                    self.number(*id)?;
                }
            }
            Op::Unary(op) => {
                let id = UNARY
                    .iter()
                    .position(|x| x == op)
                    .ok_or("invalid unary operator")?;
                self.0.extend([9, id as u8]);
            }
            Op::Binary(op, ty) => {
                let id = BINARY
                    .iter()
                    .position(|x| x == op)
                    .ok_or("invalid binary operator")?;
                self.0.extend([10, id as u8]);
                self.ty(ty, 0)?;
            }
            Op::Cast(src, dst) => {
                self.0.push(11);
                self.ty(src, 0)?;
                self.ty(dst, 0)?;
            }
            Op::Pop => self.0.push(13),
            Op::Jump(pc) => {
                self.0.push(14);
                self.number(*pc)?;
            }
            Op::JumpIf(test, pc) => {
                self.0.extend([15, *test as u8]);
                self.number(*pc)?;
            }
            Op::Call(id, argc) => {
                self.0.push(16);
                self.number(*id)?;
                self.number(*argc)?;
            }
            Op::Builtin(name, argc) => {
                self.0.push(17);
                self.string(name)?;
                self.number(*argc)?;
            }
            Op::Return => self.0.push(18),
        }
        Ok(())
    }
}

pub(super) fn decode(bytes: &[u8]) -> Result<Module, String> {
    let mut r = Reader(bytes);
    if r.take(4)? != MAGIC {
        return Err("bad magic (expected TSBC)".into());
    }
    let version = u16::from_le_bytes(r.fixed()?);
    if version != VERSION {
        return Err(format!("unsupported version {version}"));
    }
    let hash = u32::from_le_bytes(r.fixed()?);
    if checksum(r.0) != hash {
        return Err("truncated file or checksum mismatch".into());
    }
    let mut structs = Structs::new();
    for _ in 0..r.number()? {
        let name = r.string()?;
        let fields = r.list(|r| Ok((r.string()?, r.ty(0)?)))?;
        if structs.insert(name, fields).is_some() {
            return Err("duplicate struct".into());
        }
    }
    let globals = r.list(|r| {
        let ty = r.ty(0)?;
        let value = r.constant(&ty)?;
        Ok((ty, value))
    })?;
    let functions = r.list(|r| {
        Ok(Function {
            name: r.string()?,
            arity: r.number()?,
            locals: r.list(|r| r.ty(0))?,
            code: r.list(Reader::op)?,
        })
    })?;
    if !r.0.is_empty() {
        return Err("trailing data".into());
    }
    Ok(Module {
        structs,
        globals,
        functions,
    })
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let (part, rest) = self.0.split_at_checked(n).ok_or("truncated input")?;
        self.0 = rest;
        Ok(part)
    }

    fn fixed<const N: usize>(&mut self) -> Result<[u8; N], String> {
        self.take(N)?
            .try_into()
            .map_err(|_| "truncated operand".into())
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn boolean(&mut self) -> Result<bool, String> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err("invalid boolean".into()),
        }
    }

    fn number(&mut self) -> Result<usize, String> {
        Ok(u32::from_le_bytes(self.fixed()?) as usize)
    }

    fn string(&mut self) -> Result<String, String> {
        let len = self.number()?;
        Ok(std::str::from_utf8(self.take(len)?)
            .map_err(|_| "invalid UTF-8")?
            .to_owned())
    }

    // Grow only as items are decoded. A count is never an allocation request.
    fn list<T>(
        &mut self,
        mut read: impl FnMut(&mut Self) -> Result<T, String>,
    ) -> Result<Vec<T>, String> {
        let mut items = Vec::new();
        for _ in 0..self.number()? {
            items.push(read(self)?);
        }
        Ok(items)
    }

    fn ty(&mut self, depth: usize) -> Result<Type, String> {
        if depth > MAX_DEPTH {
            return Err("type nesting limit exceeded".into());
        }
        Ok(match self.byte()? {
            0 => Type::Unit,
            1 => Type::Bool,
            2 => Type::Str,
            3 => Type::F32,
            4 => Type::F64,
            5 => {
                let bits = u16::from(self.byte()?);
                if !matches!(bits, 8 | 16 | 32 | 64) {
                    return Err("invalid integer width".into());
                }
                Type::Int {
                    bits,
                    signed: self.boolean()?,
                }
            }
            6 => Type::Array {
                len: self.number()?,
                elem: Box::new(self.ty(depth + 1)?),
            },
            7 => Type::Struct(self.string()?),
            n => return Err(format!("invalid type code {n}")),
        })
    }

    fn constant(&mut self, ty: &Type) -> Result<ConstValue, String> {
        Ok(match ty {
            Type::Int { .. } => ConstValue::Int(i128::from_le_bytes(self.fixed()?)),
            Type::F32 | Type::F64 => ConstValue::Float(f64::from_le_bytes(self.fixed()?)),
            Type::Bool => ConstValue::Bool(self.boolean()?),
            Type::Str => ConstValue::Str(self.string()?),
            Type::Array { elem, len } => match self.byte()? {
                0 => {
                    let mut items = Vec::new();
                    for _ in 0..*len {
                        items.push(self.constant(elem)?);
                    }
                    ConstValue::Array(items)
                }
                1 => ConstValue::Repeat(Box::new(self.constant(elem)?), *len),
                _ => return Err("invalid array initializer".into()),
            },
            _ => return Err("invalid global type".into()),
        })
    }

    fn access(&mut self) -> Result<Access, String> {
        let root = match self.byte()? {
            0 => Root::Local(self.number()?),
            1 => Root::Global(self.number()?),
            2 => Root::Temporary,
            _ => return Err("invalid storage class".into()),
        };
        let path = self.list(|r| match r.byte()? {
            0 => Ok(Step::Index),
            1 => Ok(Step::Field(r.number()?)),
            _ => Err("invalid path component".into()),
        })?;
        Ok(Access { root, path })
    }

    fn op(&mut self) -> Result<Op, String> {
        Ok(match self.byte()? {
            0 => Op::Int(i64::from_le_bytes(self.fixed()?)),
            1 => Op::Float(f64::from_le_bytes(self.fixed()?)),
            2 => Op::Bool(self.boolean()?),
            3 => Op::Str(self.string()?),
            4 => Op::Load(self.access()?),
            5 => Op::Store(self.access()?, false),
            6 => Op::ZeroLocal(self.number()?),
            7 => Op::Array(self.number()?),
            8 => Op::Struct(self.string()?, self.list(Reader::number)?),
            9 => Op::Unary(
                *UNARY
                    .get(self.byte()? as usize)
                    .ok_or("invalid unary operator")?,
            ),
            10 => Op::Binary(
                *BINARY
                    .get(self.byte()? as usize)
                    .ok_or("invalid binary operator")?,
                self.ty(0)?,
            ),
            11 => Op::Cast(self.ty(0)?, self.ty(0)?),
            12 => Op::Store(self.access()?, true),
            13 => Op::Pop,
            14 => Op::Jump(self.number()?),
            15 => Op::JumpIf(self.boolean()?, self.number()?),
            16 => Op::Call(self.number()?, self.number()?),
            17 => Op::Builtin(self.string()?, self.number()?),
            18 => Op::Return,
            n => return Err(format!("unknown opcode {n}")),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::execute;
    use tessera_vm::Vm;

    fn file(code: Vec<Op>) -> Vec<u8> {
        let program = Program {
            structs: vec![],
            globals: vec![],
            funcs: vec![],
        };
        let main = Function {
            name: "main".into(),
            arity: 0,
            locals: vec![],
            code,
        };
        encode(&program, &[main]).unwrap()
    }

    #[test]
    fn invalid_instructions_with_valid_checksums_are_rejected() {
        for (code, expected) in [
            (vec![Op::Jump(42)], "branch target"),
            (vec![Op::Call(99, 0), Op::Return], "function index"),
            (vec![Op::Call(0, 1), Op::Return], "argument count"),
            (vec![Op::Array(u32::MAX as usize), Op::Return], "underflow"),
            (vec![Op::Int(0)], "falls off"),
            (
                vec![
                    Op::Bool(true),
                    Op::JumpIf(false, 3),
                    Op::Int(1),
                    Op::Int(2),
                    Op::Return,
                ],
                "inconsistent stack",
            ),
        ] {
            let err = execute(&file(code), &mut Vm::new()).unwrap_err();
            assert!(err.contains(expected), "{err}");
        }
    }

    #[test]
    fn unknown_opcode_and_incomplete_operand_fail_during_decode() {
        let mut bytes = file(vec![Op::Int(0), Op::Return]);
        for (opcode, expected) in [(0xff, "unknown opcode"), (0, "truncated")] {
            *bytes.last_mut().unwrap() = opcode;
            let hash = checksum(&bytes[10..]);
            bytes[6..10].copy_from_slice(&hash.to_le_bytes());
            let err = execute(&bytes, &mut Vm::new()).unwrap_err();
            assert!(err.contains(expected), "{err}");
        }
    }
}
