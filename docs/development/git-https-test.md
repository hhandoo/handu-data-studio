# Testing the Git HTTPS transport against a local server

`crates/git/tests/https.rs` pushes, clones and pulls through the app's own HTTPS transport against a real Git smart-HTTP server over TLS. It is ignored by default because it needs the server below. Development use only: the certificates are throwaway and the server listens on 127.0.0.1.

Requirements: `git` (for `git-http-backend`), `openssl`, Python 3.

```bash
S=$(mktemp -d)
mkdir -p "$S/repos"
cd "$S"
# A test CA and a server certificate for 127.0.0.1.
openssl req -x509 -newkey rsa:2048 -nodes -keyout ca.key -out ca.pem -days 2 \
  -subj "/CN=hds test CA" -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign"
openssl req -newkey rsa:2048 -nodes -keyout server.key -out server.csr -subj "/CN=127.0.0.1"
printf "subjectAltName=IP:127.0.0.1,DNS:localhost\nbasicConstraints=CA:FALSE\nextendedKeyUsage=serverAuth\n" > ext.cnf
openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial -out server.pem -days 2 -extfile ext.cnf
# An empty shared repository that accepts pushes.
git init --bare -q -b main repos/shared.git
git -C repos/shared.git config http.receivepack true
```

Start the server (from the repository root), with `test-token` as the only accepted token:

```bash
python3 scripts/git-https-test-server.py "$S/repos" "$S/server.pem" "$S/server.key" test-token 8443
```

Run the test in another terminal:

```bash
NO_PROXY=127.0.0.1 HDS_TEST_GIT_HTTPS=https://127.0.0.1:8443/shared.git HDS_TEST_GIT_CA="$S/ca.pem" HDS_TEST_GIT_TOKEN=test-token cargo test -p hds-git --test https -- --include-ignored
```

The test checks:

- a missing token and a wrong token are reported in words;
- a server certificate that is not trusted is refused;
- push, clone and pull then work.

## GitHub sign-in (device flow)

`crates/git/tests/device.rs` and `crates/bridge/tests/github_sign_in.rs` sign in against a local stand-in for GitHub's device flow, with the same test CA and server certificate:

```bash
python3 scripts/github-device-flow-test-server.py "$S/server.pem" "$S/server.key" 8444
```

```bash
NO_PROXY=127.0.0.1 HDS_TEST_DEVICE_URL=https://127.0.0.1:8444 HDS_TEST_GIT_CA="$S/ca.pem" cargo test -p hds-git --test device -- --include-ignored
```

```bash
NO_PROXY=127.0.0.1 HDS_TEST_DEVICE_URL=https://127.0.0.1:8444 HDS_TEST_GIT_CA="$S/ca.pem" cargo test -p hds_bridge --test github_sign_in -- --include-ignored
```

The stand-in answers "pending", then "slow down", then a token. Client id `denied` is declined and `expired` expires.

To run it again, empty the shared repository with `git -C "$S/repos/shared.git" update-ref -d refs/heads/main`.

The test uses `Roots::Pem` to trust only the test CA. The app always uses the operating system's verifier (`Roots::Platform`).
