# Backend development

Tessera works well for small HTTP services that connect developer tools. A file watcher can publish the last test result, a local editor can read it, and the same code can run on another machine as a single executable. The compiler checks handler argument types before you start the service. Bytecode lets you change a route and run it immediately with `tesserac`.

## Write a server

Start with `tesserac new api --server` and `tesserac run api/main.ter`. The compiler creates a new directory containing your routes in `main.ter` and the HTTP helpers in `http.ter`. Send a POST with `curl -d hello http://127.0.0.1:8080/echo` and expect `{"message":"hello"}`. Stop the process with Ctrl+C before starting another server on the same port.

### A single-file server

Save the following as `status.ter` and run `tesserac run status.ter`. Each call to `http_accept` waits for a request. Each `http_reply` completes one request and closes that connection.

```tessera
fn main() -> i64 {
    let server = http_listen("127.0.0.1:8080");
    if server < 0 { return 1; }
    print_str("Listening on " + http_addr(server));
    loop {
        let req = http_accept(server);
        if req < 0 { break; }
        if http_method(req) == "GET" && http_path(req) == "/health" {
            http_reply(req, 200, "application/json", "{\"ok\":true}\n");
        } else {
            http_reply(req, 404, "text/plain", "Unknown route\n");
        }
    }
    http_close(server);
    return 1;
}
```

From another terminal, run `curl -i http://127.0.0.1:8080/health`. The response includes `200 OK` and `{"ok":true}`. Try `/other` to see the 404 handler. Press Ctrl+C in the server terminal to stop it.

## Connect a build script

[Buildboard](https://github.com/clericall/tessera/blob/main/apps/README.md) implements a persistent build-status API. Run these commands from the repository root in separate terminals.

```sh
tesserac run apps/buildboard.ter
```

```sh
curl -fsS -X PUT --data-binary passed http://127.0.0.1:8080/builds/compiler
curl -fsS http://127.0.0.1:8080/builds/compiler
```

The [handler](https://github.com/clericall/tessera/blob/main/apps/buildboard.ter) validates job names and status values, quotes text for JSON, and writes the result before acknowledging the request. The [HTTP module](https://github.com/clericall/tessera/blob/main/std/http.ter) defines a `Request` struct and reusable JSON response functions. Import it with a path relative to your source file.

## Runtime functions

Listeners and requests have separate integer handles. The runtime accepts HTTP/1.0 and HTTP/1.1 requests with a fixed `Content-Length`. The header limit is 16 KiB and the body limit is 1 MiB. There is a five-second socket inactivity timeout. A malformed request receives a protocol error and the listener continues accepting connections. Transfer encoding, persistent connections and TLS are outside this runtime's scope. Use it for low-volume services on a trusted machine.

| Function | Behaviour |
| --- | --- |
| `http_listen(address: str) -> i64` | Bind a host and port and return a handle, or `-1` on failure. Port `0` asks the OS for a free port. |
| `http_addr(server: i64) -> str` | Bound socket address, or an empty string for a closed handle. |
| `http_accept(server: i64) -> i64` | Block until a request arrives. Return `-1` on listener failure. |
| `http_method(req: i64) -> str` | Request method such as `GET` or `PUT`. |
| `http_path(req: i64) -> str` | Request path excluding the query. Percent escapes remain intact. |
| `http_body(req: i64) -> str` | Raw body bytes. |
| `http_reply(req: i64, status: i64, mime: str, body: str) -> i64` | Consume the request and return `0` on success or `-1` on failure. HEAD responses omit the body. |
| `http_close(server: i64) -> i64` | Close a listener. Return `0` or `-1` for a bad handle. |
| `json_quote(s: str) -> str` | Escape a JSON string, including the surrounding double quotes. Invalid UTF-8 is replaced with U+FFFD. |
| `int_str(i: i64) -> str` | Format a decimal integer. |
| `str_eq(a: str, b: str) -> bool` | Compare bytes, also available as `a == b`. |
| `read_text(path: str) -> str` | Read the whole file. An empty file and a failed read both yield an empty string. |
| `write_text(path: str, value: str) -> i64` | Write a temporary file and rename it in place. Return `0` on success or `-1` on failure. |

Run `cargo test --manifest-path compiler/Cargo.toml -p tesserac --test buildboard` to exercise writes, validation, response headers and restarts across all three execution modes on a local port.
