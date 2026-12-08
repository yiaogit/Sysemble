#!/usr/bin/env python3
"""A local HTTPS git repository that requires one fixed credential.

Only the standard library is imported.  OpenSSL and git are run as the
programs the task asks for.  The token itself is never an argument: the
caller gives sha256("x-access-token:<token>") and this program compares the
digest of the Basic credential it receives.
"""
import argparse
import base64
import hashlib
import http.server
import os
import ssl
import subprocess
import sys
import tempfile


def run(argv, cwd=None, env=None):
    result = subprocess.run(argv, cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if result.returncode != 0:
        sys.stderr.write("command failed: %r\n%s\n" % (argv, result.stderr.decode("utf-8", "replace")))
        raise SystemExit(1)


class Handler(http.server.SimpleHTTPRequestHandler):
    digest = ""
    expected = ""

    def log_message(self, format, *args):
        sys.stderr.write("http %s %s\n" % (self.address_string(), format % args))

    def do_GET(self):
        header = self.headers.get("Authorization", "")
        if header.startswith("Basic "):
            try:
                decoded = base64.b64decode(header[6:]).decode("utf-8")
            except Exception:
                decoded = ""
            if hashlib.sha256(decoded.encode()).hexdigest() == self.digest:
                super().do_GET()
                return
        self.send_response(401)
        self.send_header("WWW-Authenticate", 'Basic realm="m4"')
        self.end_headers()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--dir", required=True)
    parser.add_argument("--port", type=int, default=8443)
    parser.add_argument("--digest", required=True)
    args = parser.parse_args()
    root = os.path.abspath(args.dir)
    os.makedirs(root, exist_ok=True)
    repo = os.path.join(root, "r.git")
    work = os.path.join(root, "work")
    cert = os.path.join(root, "cert.pem")
    key = os.path.join(root, "key.pem")
    if not os.path.exists(os.path.join(repo, "HEAD")):
        run(["git", "init", "--bare", repo])
        os.makedirs(work, exist_ok=True)
        run(["git", "init"], cwd=work)
        with open(os.path.join(work, "README"), "w", encoding="utf-8") as handle:
            handle.write("m4 https fixture\n")
        env = dict(os.environ)
        env.update({
            "GIT_AUTHOR_NAME": "m4", "GIT_AUTHOR_EMAIL": "m4@example.invalid",
            "GIT_COMMITTER_NAME": "m4", "GIT_COMMITTER_EMAIL": "m4@example.invalid",
        })
        run(["git", "add", "README"], cwd=work, env=env)
        run(["git", "commit", "-qm", "fixture"], cwd=work, env=env)
        run(["git", "remote", "add", "origin", "file://" + repo], cwd=work, env=env)
        run(["git", "push", "-q", "origin", "HEAD:refs/heads/main"], cwd=work, env=env)
        run(["git", "symbolic-ref", "HEAD", "refs/heads/main"], cwd=repo)
        run(["git", "update-server-info"], cwd=repo)
    if not os.path.exists(cert) or not os.path.exists(key):
        run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
             "-keyout", key, "-out", cert, "-days", "1",
             "-subj", "/CN=127.0.0.1", "-addext", "subjectAltName=IP:127.0.0.1"])
    Handler.digest = args.digest
    os.chdir(root)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", args.port), Handler)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(cert, key)
    server.socket = context.wrap_socket(server.socket, server_side=True)
    sys.stderr.write("https ready %s\n" % args.port)
    sys.stderr.flush()
    server.serve_forever()


if __name__ == "__main__":
    main()
