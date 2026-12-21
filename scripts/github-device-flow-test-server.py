#!/usr/bin/env python3
"""A local stand-in for GitHub's OAuth device flow over TLS, for testing the
app's sign-in (crates/git/src/device.rs). Development use only.

    python3 scripts/github-device-flow-test-server.py CERT KEY PORT

It listens on 127.0.0.1 only and answers like GitHub:
  POST /login/device/code        -> a device code and user code
  POST /login/oauth/access_token -> pending, then slow_down, then a token
Client id "denied" is declined, "expired" expires, anything else signs in.
It records nothing and keeps the poll count per device code in memory.
See docs/development/git-https-test.md.
"""

import http.server
import json
import ssl
import sys
import urllib.parse

CERT, KEY, PORT = sys.argv[1:4]
POLLS = {}
TOKEN = "gho_localtesttoken0123456789"


class Handler(http.server.BaseHTTPRequestHandler):
    def _answer(self, status, body):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self):
        length = int(self.headers.get("Content-Length", "0"))
        form = urllib.parse.parse_qs(self.rfile.read(length).decode())
        client = form.get("client_id", [""])[0]
        if self.headers.get("Accept") != "application/json":
            return self._answer(406, {"error": "not_acceptable"})
        if self.path == "/login/device/code":
            if form.get("scope", [""])[0] != "repo":
                return self._answer(400, {"error": "invalid_scope"})
            code = "dc-" + client
            POLLS[code] = 0
            return self._answer(200, {
                "device_code": code, "user_code": "WDJB-MJHT",
                "verification_uri": "https://github.com/login/device",
                "expires_in": 900, "interval": 1,
            })
        if self.path == "/login/oauth/access_token":
            code = form.get("device_code", [""])[0]
            if form.get("grant_type", [""])[0] != "urn:ietf:params:oauth:grant-type:device_code":
                return self._answer(400, {"error": "unsupported_grant_type"})
            if code not in POLLS:
                return self._answer(400, {"error": "incorrect_device_code"})
            POLLS[code] += 1
            n = POLLS[code]
            if client == "denied":
                return self._answer(200, {"error": "access_denied"})
            if client == "expired":
                return self._answer(200, {"error": "expired_token"})
            if n == 1:
                return self._answer(200, {"error": "authorization_pending"})
            if n == 2:
                return self._answer(200, {"error": "slow_down", "interval": 2})
            return self._answer(200, {"access_token": TOKEN, "token_type": "bearer", "scope": "repo"})
        return self._answer(404, {"error": "not_found"})

    def log_message(self, *args):
        pass


server = http.server.ThreadingHTTPServer(("127.0.0.1", int(PORT)), Handler)
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain(CERT, KEY)
server.socket = ctx.wrap_socket(server.socket, server_side=True)
server.serve_forever()
