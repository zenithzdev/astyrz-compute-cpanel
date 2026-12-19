"""Exercise the built application against a fresh, local, disposable PostgreSQL DB.

Requires PGHOST (private Unix socket), PGPORT, PGUSER and ASTYRZ_DISPOSABLE_TEST_DB=1.
Use only a disposable cluster. Does not load deployment configuration, run provider
operations, send external mail or print any account details.
"""
import base64
from concurrent.futures import ThreadPoolExecutor
import hashlib
import hmac
import http.client
import json
import os
from pathlib import Path
from queue import Queue
import re
import secrets
import socket
import socketserver
import struct
import subprocess
import sys
import tempfile
import threading
import time
from urllib.parse import quote

ROOT = Path(__file__).resolve().parents[1]
ENV = {k: os.environ[k] for k in ("PGHOST", "PGPORT", "PGUSER", "PATH", "HOME", "LD_LIBRARY_PATH") if k in os.environ}
INBOX = Queue()


class MailSink(socketserver.StreamRequestHandler):
    """Only accept mail for test identities; never relay or log message bodies."""
    def handle(self):
        self.connection.settimeout(5)
        self.wfile.write(b"220 test\r\n")
        for prefix in (b"EHLO ", b"MAIL FROM:", b"RCPT TO:"):
            line = self.rfile.readline(512)
            check(line.startswith(prefix), "SMTP handshake")
            if prefix == b"RCPT TO:":
                check(line.endswith(b"@example.invalid>\r\n"), "unexpected SMTP destination")
                recipient = line.split(b"<")[1].split(b">")[0].decode()
            self.wfile.write(b"250 OK\r\n")
        check(self.rfile.readline(512) == b"DATA\r\n", "SMTP DATA")
        self.wfile.write(b"354 ready\r\n")
        parts = []
        for _ in range(64):
            line = self.rfile.readline(8192)
            if line == b".\r\n":
                break
            parts.append(line)
        self.wfile.write(b"250 accepted\r\n")
        INBOX.put((recipient, b"".join(parts).decode()))


def take_mail(recipient, path):
    for _ in range(6):
        address, body = INBOX.get(timeout=5)
        if address == recipient and path in body:
            prefix = BASE + path + "#token="
            match = re.search('href="' + re.escape(prefix) + r'([A-Za-z0-9_-]+)"', body)
            check(match and "?token=" not in body, "expected fragment mail link")
            return match.group(1)
    raise RuntimeError("mail missing")


def check(ok, name):
    if not ok:
        raise RuntimeError(name)


def sql(query):
    p = subprocess.run(["psql", "-X", "-Atq", "-v", "ON_ERROR_STOP=1"], input=query,
                       text=True, env=ENV, capture_output=True)
    check(p.returncode == 0, "fixture SQL failed")
    return p.stdout.strip()


def request(path, method="GET", data=None, headers=None, expect=200):
    conn = http.client.HTTPConnection("127.0.0.1", PORT, timeout=20)
    try:
        conn.request(method, "/api/v1" + path, None if data is None else json.dumps(data),
                     {"Content-Type": "application/json", **(headers or {})})
        response = conn.getresponse()
        raw = response.read()
        body = json.loads(raw) if raw and response.getheader("Content-Type", "").startswith("application/json") else {}
        if expect is not None:
            check(response.status == expect, f"{method} {path.split('?')[0]}: expected {expect}, got {response.status}")
        return response.status, body, response.headers
    finally:
        conn.close()


def identity():
    return {"email": secrets.token_hex(8) + "@example.invalid", "password": secrets.token_urlsafe(24) + "a9@Z"}


def login(person):
    _, body, headers = request("/auth/login", "POST", person)
    cookie = headers["set-cookie"]
    check("httponly" in cookie.lower() and "samesite" in cookie.lower(), "session cookie flags")
    return {"Cookie": cookie.split(";")[0], "X-CSRF-Token": body["csrf_token"]}


def race(path, data, expected, headers=None):
    with ThreadPoolExecutor(max_workers=2) as workers:
        statuses = list(workers.map(lambda _: request(path, "POST", data, headers=headers, expect=None)[0], range(2)))
    check(sorted(statuses) == expected, f"concurrent {path}: got {statuses}")


def code(encoded, step):
    key = base64.b32decode(encoded + "=" * (-len(encoded) % 8))
    mac = hmac.digest(key, struct.pack(">Q", step), "sha1")
    start = mac[-1] & 15
    return f"{(int.from_bytes(mac[start:start+4], 'big') & 0x7fffffff) % 1000000:06}"


def boundaries(admin, node):
    person, other = identity(), identity()
    uid, foreign = [request("/auth/register", "POST", who, expect=201)[1]["user"]["id"] for who in (person, other)]
    a, b = login(person), login(other)
    delivered = dict(INBOX.get(timeout=5) for _ in range(2))
    for who in [person, other]:
        check(BASE + "/verify-email#token=" in delivered[who["email"]], "registration mail")
    request("/me/email/verify-request", "POST", {}, a)
    verify = take_mail(person["email"], "/verify-email")
    mine, theirs = [sql(f"""insert into vms(node_id,vmid,name,customer_id,state)
        values ('{node}',{n},'boundary-{n}','{owner}','stopped') returning id""")
        for n, owner in [(9001, uid), (9002, foreign)]]
    address = sql(f"""insert into vm_ips(vm_id,address,prefix_len,family,is_primary)
        values('{mine}','192.0.2.10',24,4,true) returning id""")
    sql(f"""insert into operations(vm_id,kind,state,customer_id) select '{mine}', 'test.event', 'succeeded', '{uid}'
        from generate_series(1,25)""")
    request("/me", expect=401)
    _, _, headers = request("/me", headers=a)
    check(headers["Cache-Control"] == "no-store" and headers["X-Request-Id"], "API cache and trace headers")
    request("/me", "PATCH", {}, {"Cookie": a["Cookie"]}, 403)
    request("/me", "PATCH", {}, {**a, "X-CSRF-Token": b["X-CSRF-Token"]}, 403)
    request("/me", "PATCH", {}, {**a, "Origin": "https://other.invalid"}, 403)
    request("/auth/login", "POST", person, {"Origin": "https://other.invalid"}, 403)
    request("/me", "PATCH", {"display_name": "Test account"}, {**a, "Origin": BASE})
    request("/admin/overview", headers=a, expect=404)
    request("/ws", headers={**a, "Origin": "https://other.invalid", "Upgrade": "websocket", "Connection":"Upgrade"}, expect=403)
    request("/vms?scope=all", headers=a, expect=403)
    for suffix in ("", "/operations", "/credentials", "/network", "/snapshots", "/backups", "/status", "/metrics"):
        request("/vms/" + theirs + suffix, headers=a, expect=404)
    request("/vms/" + theirs + "/power", "POST", {"action": "start"}, a, 404)
    request(f"/vms/{theirs}/network/{address}", "DELETE", headers=b, expect=404)
    request(f"/vms/{mine}/network/{address}", "PUT", {"rdns": "node.example.invalid"}, a)
    check(request("/vms?q=boundary", headers=a)[1]["vms"][0]["primary_ip"] == "192.0.2.10", "primary address")
    for term in ("9002", "%25", "not-found"):
        check(request("/vms?q=" + term, headers=a)[1]["total"] == 0, "filtered tenant count")
    ops = [request(f"/operations?limit=10&offset={n}", headers=a)[1]["operations"] for n in (0, 10, 20)]
    check(len({x["id"] for page in ops for x in page}) == 25, "operation ordering and offsets")
    request("/operations/" + ops[0][0]["id"], headers=b, expect=404)
    print("PASS session, CSRF, origin, tenant, IP, inventory and activity boundaries", flush=True)
    ticket = {"subject": "Server question", "body": "Test account needs an update on this VM.", "server_id": mine}
    request("/tickets", "POST", ticket, b, 404)
    tid = request("/tickets", "POST", ticket, a, 201)[1]["ticket"]["id"]
    request("/tickets/" + tid, headers=b, expect=404)
    request("/tickets/" + tid + "/messages", "POST", {"body": "An update on the question."}, b, 404)
    request("/tickets/" + tid + "/close", "POST", {}, a)
    request("/tickets/" + tid + "/messages", "POST", {"body": "This must be rejected."}, a, 409)
    invoice = sql(f"""insert into invoices(number,customer_id,currency,due_at)
        values ('TEST-001','{uid}','EUR',now()+interval '1 week') returning id""")
    for suffix in ("", "/pdf"):
        request("/billing/invoices/" + invoice + suffix, headers=b, expect=404)
        res = request("/billing/invoices/" + invoice + suffix, headers=a)
        if suffix:
            check(res[2]["Content-Type"].startswith("application/pdf"), "PDF response")
    schedules = f"/vms/{mine}/schedules"
    schedule = {"kind": "backup", "time_of_day": "03:45", "timezone": "Europe/Paris"}
    sid = request(schedules, "POST", schedule, a, 201)[1]["schedule"]["id"]
    check(not any(request(schedules, headers=a)[1]["execution"].values()), "schedule gates")
    request(schedules + "/" + sid, "PUT", {"enabled":False}, b, 404)
    request(schedules + "/" + sid, "PUT", {"enabled":False}, a)
    request(schedules + "/" + sid, "DELETE", headers=a)
    print("PASS ticket and invoice/PDF ownership, closed tickets and gated schedule lifecycle", flush=True)

    def token(scopes):
        result = request("/me/tokens", "POST", {"name": "test", "scopes": scopes, "expires_in_days": 7}, a)[1]
        return result["id"], {"Authorization": "Bearer " + result["token"]}

    tid, read = token(["vm:read"])
    check(request("/vms", headers=read)[1]["vms"][0]["primary_ip"] is None, "address scope")
    check(request("/vms/" + mine, headers=read)[1]["network"] == [], "detail network scope")
    for path in ("/me", "/me/tokens", f"/vms/{mine}/network"):
        request(path, headers=read, expect=403)
    request(f"/vms/{mine}/power", "POST", {"action": "start"}, read, 403)
    request(f"/vms/{mine}/credentials/reveal", "POST", {}, read, 403)
    request("/me/tokens/" + tid, "DELETE", headers=a)
    request("/vms", headers=read, expect=401)
    _, narrow = token(["account:read", "token:manage"])
    request("/me", headers=narrow)
    request("/vms", headers=narrow, expect=403)
    request("/me/tokens", "POST", {"name": "restricted"}, narrow, 403)
    request("/me/2fa/setup", "POST", {}, narrow, 403)
    print("PASS restricted bearer access, token revocation and session-only changes", flush=True)

    setup = request("/me/2fa/setup", "POST", {}, a)[1]
    step = int(time.time() // 30)
    # Enrol using the previous permitted window, then race the current one.
    good = {"code": code(setup["secret"], step - 1), "recovery_codes": setup["recovery_codes"]}
    request("/me/2fa/enable", "POST", {**good, "recovery_codes": ["forged"] * 10}, a, 409)
    request("/me/2fa/enable", "POST", good, a)
    request("/auth/login", "POST", person, expect=401)
    race("/auth/login", {**person, "totp_code": code(setup["secret"], step)}, [200, 401])
    race("/auth/login", {**person, "recovery_code": setup["recovery_codes"][0]}, [200, 401])
    race("/auth/email/verify", {"token": verify}, [200, 400])
    check(request("/me", headers=a)[1]["user"]["email_verified"], "verified email not persisted")
    request("/auth/password/reset-request", "POST", {"email":person["email"]})
    reset = take_mail(person["email"], "/reset-password")
    race("/auth/password/reset", {"token": reset, "password": identity()["password"]}, [200, 400])
    request("/me", headers=a, expect=401)
    request("/me", headers=narrow, expect=401)
    check(sql(f"select count(*) from sessions where user_id='{uid}' and revoked_at is null") == "0", "reset sessions")
    print("PASS factor binding, TOTP, recovery, verification and password reset concurrency", flush=True)
    operator = login(admin)
    def unpaid(number):
        return sql(f"""with inv as (
            insert into invoices(number,customer_id,currency,subtotal_cents,total_cents,due_at)
            values ('TEST-{number}','{foreign}','EUR',1500,1500,now()+interval '5 days') returning id)
            insert into invoice_items(invoice_id,server_id,description,unit_price_cents,amount_cents)
            select id,'{theirs}','one month',1500,1500 from inv returning invoice_id""")
    paid, stale = unpaid(2), unpaid(3)
    payment = {"method":"gateway","provider":"lab","provider_ref":"unique-reference"}
    race("/admin/invoices/" + paid + "/pay", payment, [200,409], operator)
    request("/admin/invoices/" + stale + "/pay", "POST", payment, operator, 409)
    check(sql(f"select count(*) from service_renewals where invoice_id='{paid}'") == "1", "duplicate renewal")
    assign = "/admin/vms/" + theirs + "/assign"
    request(assign, "POST", {"customer_id":uid}, operator)
    request("/admin/invoices/" + stale + "/pay", "POST", {"method":"manual"}, operator, 409)
    check(sql(f"select count(*) from payments where invoice_id='{stale}'") == "0", "stale payment survived")
    request(assign, "POST", {"customer_id":foreign}, operator)
    print("PASS payment concurrency, duplicate gateway reference, transfer and renewal rollback", flush=True)
    for status in ("suspended", "active"):
        request("/admin/customers/" + foreign + "/status", "POST", {"status": status}, operator)
        request("/me", headers=b, expect=401)
    request("/auth/logout", "POST", {}, operator)
    request("/me", headers=operator, expect=401)
    print("PASS suspension, reactivation and logout revocation", flush=True)
    fresh = login(other)
    request("/me/email/verify-request", "POST", {}, fresh)
    verify = take_mail(other["email"], "/verify-email")
    request("/auth/password/reset-request", "POST", {"email":other["email"]})
    reset = take_mail(other["email"], "/reset-password")
    print("PASS registration, resend and reset through loopback SMTP sink", flush=True)
    return other, verify, reset


def run():
    global BASE, PORT
    check(os.getenv("ASTYRZ_DISPOSABLE_TEST_DB") == "1" and os.path.isabs(ENV["PGHOST"])
          and "," not in ENV["PGHOST"] and ENV["PGPORT"].isdigit(), "use a private PostgreSQL test socket")
    mode = sys.argv[1] if len(sys.argv) > 1 else "debug"
    check(mode in ("debug", "release"), "choose debug or release")
    exe = ROOT / "backend/target" / mode / "astyrzd-api"
    ENV["PGDATABASE"] = name = "panel_" + secrets.token_hex(6) + "_test"
    subprocess.run(["createdb", name], env=ENV, check=True, capture_output=True)
    check(sql("select current_database()") == name, "database mismatch")
    with tempfile.TemporaryDirectory() as tmp, socketserver.ThreadingTCPServer(("127.0.0.1",0), MailSink) as smtp:
        threading.Thread(target=smtp.serve_forever,daemon=True).start()
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            PORT = sock.getsockname()[1]
        BASE = f"http://127.0.0.1:{PORT}"
        cfg = {**ENV, "DATABASE_URL": f"postgresql://{quote(ENV['PGUSER'], safe='')}@localhost:{ENV['PGPORT']}/{name}?host={quote(ENV['PGHOST'])}",
               "ASTYRZ_BIND": f"127.0.0.1:{PORT}", "ASTYRZ_PUBLIC_URL": BASE, "ASTYRZ_STATIC_DIR": str(ROOT / "frontend/dist"),
               "ASTYRZ_KEY_FILE": tmp + "/panel.key", "ASTYRZ_COOKIE_SECURE": "0", "ASTYRZ_SMTP_HOST": "127.0.0.1:" + str(smtp.server_address[1]),
               "ASTYRZ_BEHIND_PROXY": "1", "ASTYRZ_ALLOW_REGISTRATION": "1", "RUST_LOG": "error"}
        admin = identity()
        subprocess.run([exe, "create-admin", admin["email"]], cwd=tmp, env={**cfg, "ASTYRZ_ADMIN_PASSWORD": admin["password"]},
                       check=True, capture_output=True)
        node = sql("""insert into nodes(name,api_url,api_token_id,api_token_secret,enabled)
            values ('offline-test','https://127.0.0.1:1','unused',decode('00','hex'),false) returning id""")
        uid = sql("select id from users where role='admin'")
        sql(f"""insert into vms(node_id,vmid,customer_id,name,state) select '{node}',100+g,'{uid}',
            'lab-'||g::text,case when g%2=0 then 'running' else 'stopped' end from generate_series(1,110) g""")
        proc = subprocess.Popen([exe], cwd=tmp, env=cfg, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            for _ in range(200):
                try:
                    request("/ready")
                    break
                except OSError:
                    check(proc.poll() is None, "API startup failed")
                    time.sleep(.05)
            other, verify, reset = boundaries(admin, node)
            browser_env = {**ENV, "PANEL_LAB_URL": BASE, "PANEL_LAB_USER": admin["email"], "PANEL_LAB_PASSWORD": admin["password"],
                           "PANEL_LAB_CUSTOMER": other["email"], "PANEL_LAB_CUSTOMER_PASSWORD": other["password"],
                           "PANEL_LAB_VERIFY": verify, "PANEL_LAB_RESET": reset}
            subprocess.run(["node", "tests/lab.cjs"], cwd=ROOT / "frontend", env=browser_env, check=True)
            for index in range(6):
                response = request("/auth/password/reset-request", "POST", {"email":identity()["email"]},
                                   {"X-Forwarded-For":f"192.0.2.{index}, 198.51.100.5"}, 429 if index == 5 else 200)
            check(int(response[2]["Retry-After"]) > 0, "rate limit retry header")
            print("PASS appended-proxy client identity, reset budget and Retry-After", flush=True)
            migrations = len(list((ROOT / "backend/migrations").glob("*.sql")))
            check(sql("select count(*) from _sqlx_migrations where success") == str(migrations), "migration failure")
            check(sql("select count(*) from operations where state in ('running','queued')") == "0", "unexpected mutation")
            print("PASS migration history, no provider work queued", flush=True)
        finally:
            proc.terminate()
            proc.wait(timeout=15)
            smtp.shutdown()


if __name__ == "__main__":
    run()
