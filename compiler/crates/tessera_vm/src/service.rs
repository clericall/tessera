//! VM adapter for the same service primitives embedded in native programs.
use super::service_runtime as service;
use super::{Value, VmError};

pub fn call_builtin(name: &str, args: &[Value]) -> Result<Option<Value>, VmError> {
    use Value::{Bool, Int, Str};
    Ok(Some(match (name, args) {
        ("http_listen", [Str(address)]) => Int(service::listen(address)),
        ("http_addr", [Int(id)]) => Str(service::addr(*id)),
        ("http_accept", [Int(id)]) => Int(service::accept(*id)),
        ("http_method" | "http_path" | "http_body", [Int(id)]) => Str(service::field(*id, name)),
        ("http_reply", [Int(id), Int(status), Str(mime), Str(body)]) => {
            Int(service::reply(*id, *status, mime, body))
        }
        ("http_close", [Int(id)]) => Int(service::close(*id)),
        ("json_quote", [Str(s)]) => Str(service::quote(s)),
        ("int_str", [Int(i)]) => Str(i.to_string().into_bytes()),
        ("str_eq", [Str(a), Str(b)]) => Bool(a == b),
        ("read_text", [Str(path)]) => Str(service::read_text(path)),
        ("write_text", [Str(path), Str(bytes)]) => Int(service::write_text(path, bytes)),
        _ => return Ok(None),
    }))
}
