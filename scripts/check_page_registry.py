"""Run the pinned page acceptance checks through an isolated loopback registry."""
import argparse
import base64
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import io
import json
from pathlib import Path
import runpy
import subprocess
import tarfile
import tempfile
import threading


def sri(data):
    return "sha512-" + base64.b64encode(hashlib.sha512(data).digest()).decode()


def service_archive(name, entry):
    manifest = {"name": name, "version": "1.0.0",
                "magpie": {"page": {"file": "page.html", "service": entry}}}
    if entry != "index.js":
        manifest["main"] = entry
    files = {"package.json": json.dumps(manifest), "page.html": "<h1>OrcaQA</h1>",
             entry: "throw new Error('OrcaQA fixture must stay static')"}
    output = io.BytesIO()
    with tarfile.open(fileobj=output, mode="w:gz") as archive:
        for path, content in files.items():
            data = content.encode()
            info = tarfile.TarInfo("package/" + path)
            info.size = len(data)
            archive.addfile(info, io.BytesIO(data))
    return output.getvalue()


def registry(packages):
    routes = {}
    index = {}
    for (name, version), data in packages.items():
        file = f"tgz/{name.split('/')[-1]}-{version}.tgz"
        routes["/" + file] = data
        index[name] = {"latest": version, "versions": {version: {"file": file, "integrity": sri(data)}}}
    routes["/index.json"] = json.dumps({"version": 1, "packages": index}).encode()

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            body = routes.get(self.path)
            if body is None:
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *args):
            pass

    return ThreadingHTTPServer(("127.0.0.1", 0), Handler)


def run_cli(binary, home, args, test_cli=None, dist=None, succeeds=True):
    env = {"HOME": str(home), "XDG_CONFIG_HOME": str(home / ".config"),
           "TMPDIR": str(home), "PATH": "/usr/bin:/bin"}
    command = [str(binary), "--home", str(home), "plugin", "--json", *args]
    if test_cli is not None:
        env["MAGPIE_TEST_PAGE_ARGS"] = json.dumps(command)
        env["MAGPIE_TEST_PAGE_DIST"] = dist
        command = [str(test_cli), "--ignored", "--exact", "--nocapture",
                   "plugin::plugin_host::install::tests::page_registry_cli"]
    result = subprocess.run(command, cwd=home, env=env, stdin=subprocess.DEVNULL,
                            capture_output=True, text=True, timeout=30)
    if (result.returncode == 0) != succeeds:
        raise RuntimeError("Plugin command failed during loopback acceptance")
    if succeeds:
        return next(json.loads(line) for line in result.stdout.splitlines() if line.startswith("{"))


def snapshot_install(binary, test_cli, dist, name, version, digest, integrity, status):
    spec = f"{name}@{version}"

    def install(home, package, unpacked):
        target = home / ".config" / "magpie-rust" / "plugin-packages" / digest
        local = run_cli(binary, home, ["add", str(package)])
        preview = run_cli(binary, home, ["add", spec, "--dry-run"], test_cli, dist)
        for report, action in [(unpacked, "unpacked_for_review"), (local, "local_review"), (preview, "preview")]:
            assert report["action"] == action and report["executed"] is False
            assert report["compatibility"]["status"] == status and report["source"]["sha256"] == digest
            assert f"plugin add {spec} --json" in report["next"] and digest in report["next"]
            assert "plugin host" not in report["next"]
        assert not target.exists()
        output = home / "after-review.html"
        if status == "skill_snapshot":
            export = ["host", "skill-usage", "--agent", "claude", "--output", str(output)]
        else:
            export = ["host", "page", "--sha256", digest, "--output", str(output), "--allow-usage-day"]
        run_cli(binary, home, export, succeeds=False)
        assert not output.exists()

        report = run_cli(binary, home, ["add", spec, "--integrity", integrity], test_cli, dist)
        assert report["action"] == "installed_for_review" and report["executed"] is False
        assert report["compatibility"]["status"] == status and report["source"]["sha256"] == digest
        assert Path(report["source"]["path"]) == target and target.is_dir()
        next_step = report["next"]
        assert "plugin host trust" not in next_step and "plugin host enable" not in next_step
        if status == "skill_snapshot":
            assert "plugin host skill-usage" in next_step
        else:
            assert f"plugin host page --sha256 {digest}" in next_step
            assert next_step.index("explicitly agree") < next_step.index("--allow-usage-day")

    return install


def check_service_installs(binary, test_cli, home, dist, services):
    for name, entry in services:
        report = run_cli(binary, home, ["add", f"{name}@1.0.0"], test_cli, dist)
        assert report["executed"] is False and report["action"] == "installed_for_review"
        assert report["compatibility"]["status"] == "bun_entry"
        assert report["source"]["manifest"]["executable"]["entry_source"] == entry
        local = run_cli(binary, home, ["add", report["source"]["path"]])
        checked = run_cli(binary, home, ["check", report["source"]["path"]])["items"][0]
        for stage in (report, local, checked):
            assert "page service is unsupported" in stage["next"]
            assert "plugin host page" not in stage["next"]
        output = home / "service.html"
        export = ["host", "page", "--sha256", report["source"]["sha256"], "--output", str(output)]
        run_cli(binary, home, export, succeeds=False)
        assert not output.exists()
    assert not run_cli(binary, home, ["host", "list"])["plugins"]
    print("OrcaQA loopback install guidance passed for main and index page-service entries")


def main(binary, test_cli, office_archive, skill_archive):
    scripts = Path(__file__).parent
    office = runpy.run_path(str(scripts / "check_agent_office.py"))
    skill = runpy.run_path(str(scripts / "check_skill_usage.py"))
    office_name = "@magpie-community/page-agent-office"
    skill_name = skill["PACKAGE"]
    service_main = "@magpie-community/orcaqa-service-main"
    service_index = "@magpie-community/orcaqa-service-index"
    packages = {
        (office_name, "0.3.23"): office_archive.read_bytes(),
        (skill_name, "0.3.1"): skill_archive.read_bytes(),
        (service_main, "1.0.0"): service_archive(service_main, "entry.js"),
        (service_index, "1.0.0"): service_archive(service_index, "index.js"),
    }
    with registry(packages) as server, tempfile.TemporaryDirectory() as temporary:
        home = Path(temporary).resolve()
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        dist = f"http://127.0.0.1:{server.server_port}"
        try:
            office["check"](binary, home, office_archive, snapshot_install(
                binary, test_cli, dist, office_name, "0.3.23", office["DIGEST"], office["SRI"], "offline_page"))
            skill["check"](binary, skill_archive, snapshot_install(
                binary, test_cli, dist, skill_name, "0.3.1", skill["DIGEST"], skill["SRI"], "skill_snapshot"))
            check_service_installs(binary, test_cli, home, dist, [(service_main, "main"), (service_index, "index")])
        finally:
            server.shutdown()
            worker.join()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for argument in ("binary", "test_cli", "office_archive", "skill_archive"):
        parser.add_argument(argument, type=Path)
    main(*(path.resolve() for path in vars(parser.parse_args()).values()))
