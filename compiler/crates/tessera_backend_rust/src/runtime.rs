// Embedded in generated executables. Literal strings borrow their bytes.
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};

pub type Str = Cow<'static, [u8]>;

pub const fn lit(bytes: &'static [u8]) -> Str {
    Cow::Borrowed(bytes)
}
pub fn byte_at(s: Str, i: i64) -> i64 {
    s[i as usize] as i64
}
pub fn len(s: Str) -> i64 {
    s.len() as i64
}
pub fn str_eq(a: Str, b: Str) -> bool {
    a == b
}
pub fn concat(a: Str, b: Str) -> Str {
    let mut bytes = a.into_owned();
    bytes.extend_from_slice(&b);
    bytes.into()
}
pub fn substr(s: Str, start: i64, count: i64) -> Str {
    let start = start.clamp(0, s.len() as i64) as usize;
    let n = count.clamp(0, (s.len() - start) as i64) as usize;
    match s {
        Cow::Borrowed(bytes) => lit(&bytes[start..start + n]),
        Cow::Owned(bytes) => bytes[start..start + n].to_vec().into(),
    }
}

pub fn read_line() -> Str {
    let mut bytes = Vec::new();
    if io::stdin().lock().read_until(b'\n', &mut bytes).is_err() {
        return Str::default();
    }
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
    }
    if bytes.last() == Some(&b'\r') {
        bytes.pop();
    }
    bytes.into()
}
pub fn putstr(s: Str) {
    let _ = io::stdout().write_all(&s);
}
pub fn putc(ch: i64) {
    let _ = io::stdout().write_all(&[ch as u8]);
}
pub fn putint(i: i64) {
    print!("{i}");
}
pub fn print_i64(i: i64) {
    println!("{i}");
}
pub fn print_uint(i: u64) {
    println!("{i}");
}
pub fn print_bool(b: bool) {
    println!("{b}");
}
pub fn print_str(s: Str) {
    putstr(s);
    putc(10);
}
pub fn flush() {
    let _ = io::stdout().flush();
}
pub fn argc() -> i64 {
    std::env::args_os().skip(1).count() as i64
}
pub fn arg(i: i64) -> Str {
    if i < 0 {
        return Str::default();
    }
    std::env::args_os()
        .skip(1)
        .nth(i as usize)
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
        .into_bytes()
        .into()
}
pub fn int_str(i: i64) -> Str {
    i.to_string().into_bytes().into()
}
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

struct Input {
    file: BufReader<File>,
    eof: bool,
}
#[derive(Default)]
struct Files {
    next: i64,
    open: HashMap<i64, Input>,
}
thread_local! { static FILES: RefCell<Files> = RefCell::default(); }

pub fn fopen(path: Str) -> i64 {
    let Ok(path) = std::str::from_utf8(&path) else {
        return -1;
    };
    let Ok(file) = File::open(path) else {
        return -1;
    };
    FILES.with_borrow_mut(|files| {
        files.next += 1;
        files.open.insert(
            files.next,
            Input {
                file: BufReader::new(file),
                eof: false,
            },
        );
        files.next
    })
}

fn read<const N: usize>(h: i64) -> Option<[u8; N]> {
    FILES.with_borrow_mut(|files| {
        let input = files.open.get_mut(&h)?;
        let mut buf = [0; N];
        if input.file.read_exact(&mut buf).is_err() {
            input.eof = true;
            return None;
        }
        Some(buf)
    })
}
pub fn fread_u8(h: i64) -> i64 {
    read(h).map_or(-1, |[b]| b as i64)
}
pub fn fread_i16(h: i64) -> i64 {
    read(h).map_or(-1, |b| i16::from_le_bytes(b) as i64)
}
pub fn fread_i32(h: i64) -> i64 {
    read(h).map_or(-1, |b| i32::from_le_bytes(b) as i64)
}
pub fn feof(h: i64) -> bool {
    FILES.with_borrow(|f| f.open.get(&h).is_none_or(|s| s.eof))
}
pub fn fclose(h: i64) -> i64 {
    FILES.with_borrow_mut(|f| if f.open.remove(&h).is_some() { 0 } else { -1 })
}
pub fn fsize(h: i64) -> i64 {
    FILES.with_borrow(|f| {
        f.open
            .get(&h)
            .and_then(|s| s.file.get_ref().metadata().ok())
            .map_or(-1, |m| m.len() as i64)
    })
}
pub fn fseek(h: i64, offset: i64) -> i64 {
    FILES.with_borrow_mut(|files| {
        let Some(s) = files.open.get_mut(&h) else {
            return -1;
        };
        if offset < 0 || s.file.seek(SeekFrom::Start(offset as u64)).is_err() {
            return -1;
        }
        s.eof = false;
        0
    })
}

pub fn popcount(x: u64) -> i32 {
    x.count_ones() as i32
}
pub fn ctz(x: u64) -> i32 {
    x.trailing_zeros() as i32
}
pub fn clz(x: u64) -> i32 {
    x.leading_zeros() as i32
}
pub fn rotl(x: u64, n: u64) -> u64 {
    x.rotate_left(n as u32)
}
pub fn rotr(x: u64, n: u64) -> u64 {
    x.rotate_right(n as u32)
}
pub fn btable_index(occ: u64, mask: u64, _shift: i64) -> i64 {
    pext(occ, mask) as i64
}

#[cfg(all(target_arch = "x86_64", target_feature = "bmi2"))]
pub fn pext(x: u64, mask: u64) -> u64 {
    // SAFETY: this function is compiled only for targets requiring BMI2.
    unsafe { std::arch::x86_64::_pext_u64(x, mask) }
}
#[cfg(all(target_arch = "x86_64", target_feature = "bmi2"))]
pub fn pdep(x: u64, mask: u64) -> u64 {
    // SAFETY: this function is compiled only for targets requiring BMI2.
    unsafe { std::arch::x86_64::_pdep_u64(x, mask) }
}

#[cfg(not(all(target_arch = "x86_64", target_feature = "bmi2")))]
pub fn pext(x: u64, mut mask: u64) -> u64 {
    let (mut result, mut bit) = (0, 1);
    while mask != 0 {
        if x & (mask & mask.wrapping_neg()) != 0 {
            result |= bit;
        }
        mask &= mask - 1;
        bit <<= 1;
    }
    result
}
#[cfg(not(all(target_arch = "x86_64", target_feature = "bmi2")))]
pub fn pdep(mut x: u64, mut mask: u64) -> u64 {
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
pub fn clmul(x: u64, mut y: u64) -> u64 {
    let mut result = 0;
    while y != 0 {
        result ^= x << y.trailing_zeros();
        y &= y - 1;
    }
    result
}

pub fn http_listen(address: Str) -> i64 {
    service::listen(&address)
}
pub fn http_addr(server: i64) -> Str {
    service::addr(server).into()
}
pub fn http_accept(server: i64) -> i64 {
    service::accept(server)
}
pub fn http_method(req: i64) -> Str {
    service::field(req, "http_method").into()
}
pub fn http_path(req: i64) -> Str {
    service::field(req, "http_path").into()
}
pub fn http_body(req: i64) -> Str {
    service::field(req, "http_body").into()
}
pub fn http_reply(req: i64, code: i64, mime: Str, body: Str) -> i64 {
    service::reply(req, code, &mime, &body)
}
pub fn http_close(server: i64) -> i64 {
    service::close(server)
}
pub fn json_quote(value: Str) -> Str {
    service::quote(&value).into()
}
pub fn read_text(path: Str) -> Str {
    service::read_text(&path).into()
}
pub fn write_text(path: Str, value: Str) -> i64 {
    service::write_text(&path, &value)
}
