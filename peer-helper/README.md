# Stats transport prototype

The helper builds against Tailcat v0.8.0 at commit
`b9491c13c63925af4119aca70bd21b1691ff3d5b`. The Go checksum database
and `go.sum` verify the module contents. The prototype workflow builds and
exercises the extracted archives on Windows x64, macOS arm64 and Linux x64.

The identity holds the WireGuard private key and the relay configuration
needed for a stable address across restarts. Store it in a private profile
directory. Share the address and public key through the pairing channel.
The address includes a pre-shared key, so fetch reads it from standard
input as a JSON string.

The listener checks the public key at admission and checks the local
allowlist again for every request. It invokes only `stats --export` through
a locally configured executable path. The listener opens connections to
Tailcat's relays and may exchange connectivity traffic at idle. It reads
stats only after receiving the fixed request from an authorized client.

The smoke test uses temporary profiles and a synthetic exporter. It
exercises transport without registering a login service. Release installer
integration, login lifecycle, and cache behavior require testing through
the main application.
