"""Exercise the real host and pinned original packages using only synthetic identities."""
import json
import os
import pathlib
import pty
import select
import shutil
import subprocess
import sys
import time
import urllib.error
import urllib.request

root = pathlib.Path(sys.argv[1]).resolve()
binary = pathlib.Path(sys.argv[2]).resolve()
bun = os.environ.get("MAGPIE_TEST_BUN")
if not bun:
    check = subprocess.run([str(binary), "plugin", "host", "bun", "--json"],capture_output=True,check=True)
    report = json.loads(check.stdout)
    if report["source"] == "managed":
        bun = pathlib.Path(os.environ.get("MAGPIE_RUST_BUN_HOME",pathlib.Path.home())) / ".magpie-rust-bun" / "bun-1.5.0"
    elif report["source"] == "path":
        bun = shutil.which("bun")
if not bun:
    sys.exit("Set MAGPIE_TEST_BUN to a Bun >=1.5.0 executable.")
shim = root / "bun"
shutil.copyfile(pathlib.Path(__file__).with_name("mock.mjs"), root / "mock.mjs")
shim.write_text('#!/bin/sh\nexec "$0.real" --preload "$0.mock.mjs" "$@"\n')
(root / "bun.real").symlink_to(pathlib.Path(bun).resolve())
(root / "bun.mock.mjs").symlink_to(root / "mock.mjs")
shim.chmod(0o700)
local = "sk-magpie-gateway-test"
model_api = urllib.request.build_opener(urllib.request.ProxyHandler({}))


def passed(name, step):
    print(f"PASS {name} {step}", flush=True)


def check_package(name):
    home = root / name
    home.mkdir(mode=0o700)
    env = dict(HOME=str(home), PATH=str(root), TMPDIR=str(root),
               MAGPIE_PLUGIN_LOCAL_KEY=local, MAGPIE_RUST_BUN_HOME=str(home))
    cmd = [str(binary), "--home", str(home), "plugin", "--json", "host"]
    alias = ["--name", name]
    account = alias + ["--provider", name]

    def run(action, *args):
        master, slave = pty.openpty()
        try:
            result = subprocess.run(cmd + [action, *args], env=env, stdin=subprocess.DEVNULL,
                                    stdout=subprocess.PIPE, stderr=slave, timeout=25)
            if result.returncode:
                raise RuntimeError(f"{name} {action} failed (diagnostics withheld)")
            return json.loads(result.stdout)
        finally:
            os.close(slave)
            os.close(master)

    report = run("bun")
    assert report["compatible"] and report["source"] == "path", report["hint"]
    path = str(root / "packages" / name)
    package = run("inspect", path)
    passed(name, "inspect " + package["version"])
    run("trust", *alias, path, "--sha256", package["sha256"])
    passed(name, "trust")
    run("enable", *alias)
    passed(name, "enable")
    methods = run("auth-methods", *alias)["providers"]
    first = next(p["methods"][0] for p in methods if p["provider"] == name)
    if os.environ.get("MAGPIE_BASELINE") == "1":
        assert first == "oauth"
    else:
        assert first["index"] == 0 and first["type"] == "oauth" and first["label"]
    passed(name, "auth-methods")
    if os.environ.get("MAGPIE_BASELINE") == "1":
        assert subprocess.run(cmd+["login","--help"],env=env,capture_output=True).returncode != 0
        passed(name, "baseline has no login command")
        return baseline(name, account, cmd, env)
    run("login", *account)
    passed(name, "login (local simulation)")
    status = run("status", *account)
    assert status["logged_in"] and set(status) == {"logged_in", "expires"}
    passed(name, "status")
    config = home / ".config" / "magpie-rust"
    record, = config.glob("plugin-auth-*.json")
    assert record.stat().st_mode & 0o777 == 0o600

    proc = subprocess.Popen(cmd + ["serve", *account, "--listen", "127.0.0.1:0", "--oauth",
                                   "--gateway-key-env", "MAGPIE_PLUGIN_LOCAL_KEY", "--timeout", "15"],
                            env=env, stdin=subprocess.DEVNULL, stderr=subprocess.PIPE,
                            stdout=subprocess.DEVNULL)
    try:
        assert select.select([proc.stderr], [], [], 20)[0], "gateway timeout"
        line = json.loads(proc.stderr.readline())
        assert "gateway" in line, line.get("error", "serve failed")
        origin = line["gateway"]
        assert origin.startswith("http://127.0.0.1:")
        passed(name, "serve")

        def request(endpoint, body=None):
            headers = {"Authorization": "Bearer " + local, "Content-Type": "application/json"}
            data = json.dumps(body).encode() if body else None
            req = urllib.request.Request(origin + "/v1/" + endpoint, data, headers)
            with model_api.open(req, timeout=20) as res:
                assert res.status == 200
                return res.read()

        models = json.loads(request("models"))["data"]
        passed(name, f"/v1/models ({len(models)})")
        query = {"model": models[0]["id"], "messages": [{"role": "user", "content": "ping"}]}
        answer = json.loads(request("chat/completions", query))
        assert "pong" in answer["choices"][0]["message"]["content"]
        passed(name, "chat")
        events = request("chat/completions", dict(query, stream=True))
        assert b"pong" in events and b"[DONE]" in events
        passed(name, "stream")

        if name == "workbuddy":
            def expire():
                entry = json.loads(record.read_text())
                entry["accounts"][name]["expires"] = 1
                record.write_text(json.dumps(entry))

            expire()
            request("models")
            assert run("status", *account)["expires"] > time.time() * 1000
            assert (root / "renewals").read_text().splitlines() == ["renewed"]
            passed(name, "expired -> auth.refresh -> persisted")
            (root / "reject").touch()
            expire()
            try:
                request("models")
                raise AssertionError("refused renewal succeeded")
            except urllib.error.HTTPError as error:
                assert error.code == 401 and b"login" in error.read()
            assert "refused" in (root / "renewals").read_text().splitlines()
            passed(name, "renewal refused -> 401 login hint")
        else:
            assert status["expires"] == 0
            passed(name, "desktop account has no rotating token in this fixture")
    finally:
        proc.terminate()
        proc.wait(timeout=10)
    run("logout", *account)
    assert not run("status", *account)["logged_in"]
    assert not record.exists() and not list(config.glob("oauth-*"))
    passed(name, "logout + record and profile removed")


def baseline(name, account, cmd, env):
    env["MAGPIE_PLUGIN_API_KEY"] = "synthetic-key"
    daemon = subprocess.Popen(cmd+["serve",*account,"--listen","127.0.0.1:0","--gateway-key-env",
                                   "MAGPIE_PLUGIN_LOCAL_KEY","--api-key-env","MAGPIE_PLUGIN_API_KEY","--timeout","3"],
                              env=env, stderr=subprocess.PIPE, stdout=subprocess.DEVNULL)
    try:
        assert select.select([daemon.stderr], [], [], 12)[0]
        base = json.loads(daemon.stderr.readline())["gateway"]
        assert base.startswith("http://127.0.0.1:")
        headers={"Authorization":"Bearer "+local,"Content-Type":"application/json"}
        models=json.loads(model_api.open(urllib.request.Request(base+"/v1/models",headers=headers),timeout=10).read())["data"]
        payload=json.dumps({"model":models[0]["id"],"messages":[{"role":"user","content":"ping"}]}).encode()
        try:
            with model_api.open(urllib.request.Request(base+"/v1/chat/completions",payload,headers),timeout=10) as response:
                print(name,"baseline",response.status)
        except urllib.error.HTTPError as error:
            print(name,"baseline",error.code,flush=True)
    finally:
        daemon.terminate()
        daemon.wait(timeout=10)


for package in ["doubao-work", "kimi-work", "workbuddy"]:
    check_package(package)
