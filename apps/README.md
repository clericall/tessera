# Buildboard

Buildboard tells you whether the last build of a local project passed. Run it beside a test watcher or a self-hosted CI runner. Each job has a URL and a single JSON file. A script can update the result and an editor or dashboard can read it after the script exits.

## Start the service

From the repository root with `tesserac` on your path, run

```sh
tesserac run apps/buildboard.ter
```

The default address is `127.0.0.1:8080`. To choose a port and an existing directory for the results, pass both after `--`.

```sh
mkdir results
tesserac run apps/buildboard.ter -- 127.0.0.1:9090 results
```

The examples below use the default port. Run them in a second terminal. In Windows PowerShell use `curl.exe` for the curl commands.

```sh
curl -fsS http://127.0.0.1:8080/health
curl -fsS -X PUT --data-binary running http://127.0.0.1:8080/builds/tests
curl -fsS -X PUT --data-binary passed http://127.0.0.1:8080/builds/tests
curl -fsS http://127.0.0.1:8080/builds/tests
```

The last request returns a document like this one.

```json
{"job":"tests","status":"passed","detail":"","updated_ms":1797152400000}
```

Stop the server with Ctrl+C. Restart it in the same directory and repeat the GET. The server reads `buildboard-tests.json` from disk.

## Report a real command result

This shell script preserves the exit code of the tests. Replace the Cargo command with your project's test command to monitor a different project.

```sh
url=http://127.0.0.1:8080/builds/tessera
curl -fsS -X PUT --data-binary running "$url"
code=0
cargo test --manifest-path compiler/Cargo.toml --workspace --locked || code=$?
state=passed
if [ "$code" -ne 0 ]; then state=failed; fi
printf '%s\ncommit %s, exit %s' "$state" "$(git rev-parse --short HEAD)" "$code" |
  curl -fsS -X PUT --data-binary @- "$url"
exit "$code"
```

For a standalone executable, use `tesserac build apps/buildboard.ter -o buildboard` on Unix or `tesserac build apps/buildboard.ter -o buildboard.exe` on Windows. The executable takes the same address and directory as positional arguments, without the `--` separator.

## API

| Request | Result |
| --- | --- |
| `GET /health` | `200` and `{"ok":true}` |
| `PUT /builds/<job>` | Replace the job's result and return it with `200` |
| `GET /builds/<job>` | Latest result or `404` if unavailable |
| `HEAD` on either read route | Same headers as GET with an empty body |

Job names contain 1–64 lowercase ASCII letters, digits, underscores or hyphens. Send a plain-text body with `running`, `passed`, `failed` or `cancelled` on the first line. Any following lines become `detail`. The server timestamps each accepted result in Unix milliseconds. A second update replaces the first.

Invalid input returns `400`, an unsupported method returns `405`, a body over 2,048 bytes returns `413` and an unsuccessful write returns `500`. The previous result survives a failed update. The data directory must exist and be writable.

Buildboard serves one request at a time over plain HTTP. Anyone with access to the listener can update results. The default loopback address suits local automation. See the [backend guide](../docs/wiki/Backend-Development.md) for the runtime API and [the source](buildboard.ter) for the routes.
