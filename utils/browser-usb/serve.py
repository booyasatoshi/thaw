#!/usr/bin/env python3
"""Loopback file host/receipt recorder; all thermostat transport runs in the browser."""

import argparse
import json
import re
import threading
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit

HERE = Path(__file__).resolve().parent
STATIC = {
    "/": "index.html",
    "/index.html": "index.html",
    "/wizard.mjs": "wizard.mjs",
    "/host.mjs": "host.mjs",
    "/portable-identity.mjs": "portable-identity.mjs",
    "/factory-reset.mjs": "factory-reset.mjs",
    "/verify.mjs": "verify.mjs",
    "/sdp.mjs": "sdp.mjs",
    "/recovery.mjs": "recovery.mjs",
    "/guide.png": "assets/hold-guide.png",
}


def begin_new_attempt(assets, previous_id):
    """Reset browser state only, preserving the failed attempt as a receipt."""
    prepared = json.loads((assets / "assets.json").read_text())
    receipt_file = assets / "browser-receipt.json"
    previous = json.loads(receipt_file.read_text())
    if (
        not isinstance(previous_id, str)
        or not re.fullmatch(r"[A-Za-z0-9_-]{8,64}", previous_id)
        or previous_id != prepared.get("attemptId")
        or previous_id != previous.get("attemptId")
        or previous.get("expectedSerial") != prepared["expectedSerial"]
        or previous.get("deviceWritesStarted") is not False
        or not previous.get("error")
    ):
        raise ValueError("A new run requires this stopped attempt with no firmware writes")
    next_id = uuid.uuid4().hex
    history = assets / "attempt-receipts"
    history.mkdir(mode=0o700, exist_ok=True)
    receipt_file.replace(history / f"{previous_id}-{next_id}.json")
    prepared.update(attemptId=next_id, requiresApplicationStart=True, previousAttemptId=previous_id)
    temporary = assets / ".assets-next.json"
    temporary.write_text(json.dumps(prepared, indent=2) + "\n")
    temporary.chmod(0o600)
    temporary.replace(assets / "assets.json")
    return prepared


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--assets", required=True, type=Path)
    parser.add_argument("--port", type=int, default=8768)
    args = parser.parse_args()
    assets = args.assets.resolve()
    pinned_port = None
    state_lock = threading.RLock()
    pin_file = assets / "initial-target.json"

    def inventory():
        result = []
        for directory in Path("/sys/bus/usb/devices").iterdir():
            try:
                vendor = (directory / "idVendor").read_text().strip()
                product = (directory / "idProduct").read_text().strip()
                if (vendor, product) not in {
                    ("2464", "0030"),
                    ("2464", "0031"),
                    ("15a2", "0071"),
                    ("18d1", "4ee0"),
                    ("0525", "a4a7"),
                }:
                    continue
                serial_file = directory / "serial"
                result.append(
                    {
                        "port": directory.name,
                        "vendor": vendor,
                        "product": product,
                        "serial": serial_file.read_text().strip() if serial_file.exists() else None,
                        "connectionId": f"{(directory / 'busnum').read_text().strip()}:{(directory / 'devnum').read_text().strip()}",
                    }
                )
            except OSError:
                continue
        return result

    def manifest():
        return json.loads((assets / "assets.json").read_text())

    def serial_users(port):
        if not port:
            return []
        device = Path("/sys/bus/usb/devices") / port
        names = {f"/dev/{item.name}" for item in device.rglob("ttyACM*") if item.is_dir()}
        if not names:
            return []
        users = []
        for process in Path("/proc").iterdir():
            if not process.name.isdigit():
                continue
            try:
                name = (process / "comm").read_text().strip()
                # Browser-owned serial descriptors are expected during a run.
                if name.lower().startswith(("brave", "chrome", "chromium", "msedge")):
                    continue
                for fd in (process / "fd").iterdir():
                    try:
                        target = str(fd.readlink())
                    except OSError:
                        continue
                    if target in names:
                        users.append({"pid": int(process.name), "name": name, "port": target})
                        break
            except (OSError, PermissionError):
                continue
        return users

    def guard():
        # Linux-only read-only trial supervision; no USB transport runs here.
        nonlocal pinned_port
        expected = manifest()["expectedSerial"]
        units = inventory()
        if pinned_port is None:
            initial = [unit for unit in units if unit["serial"] == expected and unit["vendor"] == "2464"]
            if len(initial) == 1:
                pinned_port = initial[0]["port"]
                pin_file.write_text(json.dumps({"expectedSerial": expected, "port": pinned_port}) + "\n")
                pin_file.chmod(0o600)
            elif pin_file.exists():
                previous = json.loads(pin_file.read_text())
                if previous.get("expectedSerial") == expected and isinstance(previous.get("port"), str):
                    pinned_port = previous["port"]
        current = [unit for unit in units if unit["port"] == pinned_port]
        ready = len(units) == 1 and len(current) == 1
        if current and current[0]["vendor"] == "2464" and current[0]["serial"] != expected:
            ready = False
        return {
            "expectedSerial": expected,
            "initialAppSerialVerified": pinned_port is not None,
            "samePhysicalPort": bool(current),
            "onlyOneThermostat": len(units) == 1,
            "ready": ready,
            "current": current[0] if len(current) == 1 else None,
            "externalSerialUsers": serial_users(pinned_port),
            "limitation": "Read-only Linux physical-port supervision for this trial; browser metadata alone does not prove continuity.",
        }

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_args):
            pass

        def reply(self, status, body=b"", content_type="text/plain"):
            self.send_response(status)
            for key, value in {
                "Content-Type": content_type,
                "Cache-Control": "no-store",
                "Referrer-Policy": "no-referrer",
                "X-Content-Type-Options": "nosniff",
                "X-Frame-Options": "DENY",
                "Permissions-Policy": "usb=(self), hid=(self), serial=(self)",
                "Content-Security-Policy": "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; frame-ancestors 'none'; form-action 'none'; base-uri 'none'; object-src 'none'",
                "Content-Length": str(len(body)),
            }.items():
                self.send_header(key, value)
            self.end_headers()
            if self.command != "HEAD":
                self.wfile.write(body)

        def allowed(self):
            return self.headers.get("Host") in {f"127.0.0.1:{args.port}", f"localhost:{args.port}"}

        def do_GET(self):
            if not self.allowed():
                return self.reply(403, b"Loopback host required")
            route = urlsplit(self.path).path
            try:
                if route in STATIC:
                    file = HERE / STATIC[route]
                    kind = {".html": "text/html; charset=utf-8", ".png": "image/png"}.get(
                        file.suffix, "text/javascript; charset=utf-8"
                    )
                    return self.reply(200, file.read_bytes(), kind)
                prepared = manifest()
                if route == "/manifest.json":
                    # Only public inventory fields are exposed; never setup passwords/options.
                    guard()
                    return self.reply(200, json.dumps(prepared).encode(), "application/json")
                if route == "/guard":
                    return self.reply(200, json.dumps(guard()).encode(), "application/json")
                if route == "/receipt":
                    file = assets / "browser-receipt.json"
                    return self.reply(200, file.read_bytes() if file.exists() else b"null", "application/json")
                if route.startswith("/assets/"):
                    name = route.removeprefix("/assets/")
                    entry = prepared["files"].get(name)
                    if entry:
                        file = (assets / entry["path"]).resolve()
                        if assets not in file.parents:
                            return self.reply(403)
                        return self.reply(200, file.read_bytes(), "application/octet-stream")
                return self.reply(404)
            except (OSError, ValueError, KeyError):
                return self.reply(503, b"Prepared installation files are unavailable")

        do_HEAD = do_GET

        def do_POST(self):
            origin = self.headers.get("Origin")
            if not self.allowed() or origin not in {f"http://127.0.0.1:{args.port}", f"http://localhost:{args.port}"}:
                return self.reply(403)
            route = urlsplit(self.path).path
            if route not in {"/receipt", "/new-attempt"}:
                return self.reply(404)
            try:
                length = int(self.headers.get("Content-Length", "0"))
                if not 0 < length <= 262144:
                    return self.reply(413)
                payload = json.loads(self.rfile.read(length))
                with state_lock:
                    if route == "/new-attempt":
                        try:
                            prepared = begin_new_attempt(assets, payload.get("previousAttemptId"))
                        except (OSError, ValueError, AttributeError):
                            return self.reply(409, b"The stopped attempt cannot be restarted")
                        return self.reply(200, json.dumps(prepared).encode(), "application/json")
                    prepared = manifest()
                    if payload.get("expectedSerial") != prepared["expectedSerial"] or payload.get(
                        "attemptId"
                    ) != prepared.get("attemptId"):
                        return self.reply(409, b"Receipt belongs to a different installation attempt")
                    out = assets / "browser-receipt.json"
                    temporary = assets / ".receipt-next.json"
                    temporary.write_text(json.dumps(payload, indent=2) + "\n")
                    temporary.chmod(0o600)
                    temporary.replace(out)
                    return self.reply(200, b"Saved")
            except (OSError, ValueError, KeyError):
                return self.reply(400)

    server = ThreadingHTTPServer(("127.0.0.1", args.port), Handler)
    print(f"Browser USB installer: http://127.0.0.1:{args.port}/", flush=True)
    server.serve_forever()


if __name__ == "__main__":
    main()
