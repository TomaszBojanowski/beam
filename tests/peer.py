#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
#
# A device of the LocalSend protocol for screenshots and tests: it announces
# itself, answers /register and /info, with --accept takes whatever is sent to
# it and throws it away, and with --send sends a made up folder. It does not
# check who it talks to, which a real device does.
#
# Usage: peer.py ALIAS TYPE MODEL PORT [--accept] [--send FOLDER FILES BYTES TARGET]
#                [--slow SECONDS] [--wait SECONDS] [--certificate FOLDER]
#   TYPE is mobile, desktop, web, headless or server. Needs openssl.
#   --slow is how long the files take, in both directions, and --wait how long it thinks
#   before it accepts them.
#   With --certificate it is the same device every time: its certificate stays in FOLDER.

import argparse
import hashlib
import http.client
import json
import pathlib
import socket
import ssl
import subprocess
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

GROUP, PORT = "224.0.0.167", 53317


def certificate(folder):
    files = [str(folder / name) for name in ("cert.pem", "key.pem")]
    if not pathlib.Path(files[0]).exists():
        subprocess.run(
            ["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1",
             "-nodes", "-days", "30", "-subj", "/CN=Peer", "-out", files[0], "-keyout", files[1]],
            check=True, capture_output=True,
        )
    der = ssl.PEM_cert_to_DER_cert(pathlib.Path(files[0]).read_text())
    return files, hashlib.sha256(der).hexdigest().upper()


def serve(info, files, args):
    pause = 0

    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def do_POST(self):
            nonlocal pause
            request = self.rfile.read(int(self.headers.get("Content-Length") or 0))
            if args.accept and self.path.startswith("/api/localsend/v2/prepare-upload"):
                offer = json.loads(request)["files"]
                pause = args.slow / len(offer)
                time.sleep(args.wait)
                answer = {"sessionId": "session", "files": {i: f"token-{i}" for i in offer}}
            elif args.accept and self.path.startswith("/api/localsend/v2/upload"):
                time.sleep(pause)
                answer = None
            else:
                answer = info
            body = b"" if answer is None else json.dumps(answer).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        # /info
        do_GET = do_POST

        def log_message(self, *args):
            pass

    server = ThreadingHTTPServer(("", info["port"]), Handler)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(*files)
    server.socket = context.wrap_socket(server.socket, server_side=True)
    threading.Thread(target=server.serve_forever, daemon=True).start()


def announce(info):
    sender = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sender.sendto(json.dumps({**info, "announce": True}).encode(), (GROUP, PORT))


def send(info, files, args):
    folder, count, size, target = args.send
    count, size = int(count), int(size)
    context = ssl._create_unverified_context()
    context.load_cert_chain(*files)
    api = http.client.HTTPSConnection(target, PORT, context=context)
    each = size // count
    offer = {
        str(i): {"id": str(i), "fileName": f"{folder}/IMG_{1200 + i}.HEIC", "size": each,
                 "fileType": "image/heic"}
        for i in range(count)
    }
    api.request("POST", "/api/localsend/v2/prepare-upload",
                json.dumps({"info": info, "files": offer}), {"Content-Type": "application/json"})
    answer = api.getresponse()
    text = answer.read()
    print("prepare-upload", answer.status, flush=True)
    if answer.status != 200:
        return
    session = json.loads(text)
    for i, token in session["files"].items():
        query = f"sessionId={session['sessionId']}&fileId={i}&token={token}"
        api.request("POST", f"/api/localsend/v2/upload?{query}", bytes(each))
        answer = api.getresponse()
        answer.read()
        time.sleep(args.slow / count)
    print("sent, the last answer", answer.status, flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("alias")
    parser.add_argument("type")
    parser.add_argument("model")
    parser.add_argument("port", type=int)
    parser.add_argument("--accept", action="store_true")
    parser.add_argument("--send", nargs=4, metavar=("FOLDER", "FILES", "BYTES", "TARGET"))
    parser.add_argument("--slow", type=float, default=0)
    parser.add_argument("--wait", type=float, default=0)
    parser.add_argument("--certificate", type=pathlib.Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as folder:
        files, fingerprint = certificate(args.certificate or pathlib.Path(folder))
        info = {"alias": args.alias, "version": "2.1", "deviceModel": args.model,
                "deviceType": args.type, "fingerprint": fingerprint, "port": args.port,
                "protocol": "https", "download": False}
        serve(info, files, args)
        announce(info)
        if args.send:
            send(info, files, args)
        while True:
            time.sleep(60)


if __name__ == "__main__":
    main()
