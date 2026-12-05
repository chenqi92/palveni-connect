#!/usr/bin/env bash
# Checks the structure of built node packages (.spk, .fpk, .tar.gz) the way
# DSM, fnOS and people unpacking them expect it, without those systems:
#   scripts/package/check.sh dist/*
set -euo pipefail
exec python3 -I - "$@" <<'PY'
import hashlib, io, json, re, struct, sys, tarfile

problems = []

def fail(package, message):
    problems.append(f"{package}: {message}")

def machine(data):
    """CPU of an executable: x86_64, aarch64, universal (macOS) or None."""
    if data[:4] == b"\x7fELF":
        return {62: "x86_64", 183: "aarch64"}.get(struct.unpack("<H", data[18:20])[0])
    if data[:4] in (b"\xca\xfe\xba\xbe", b"\xbe\xba\xfe\xca"):
        return "universal"
    return None

def png_size(data):
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        return None
    return struct.unpack(">II", data[16:24])

def members(tar):
    return {m.name.lstrip("./"): m for m in tar.getmembers() if m.name not in (".", "./")}

def read(tar, member):
    return tar.extractfile(member).read()

def key_values(text):
    values = {}
    for line in text.splitlines():
        match = re.match(r'\s*([A-Za-z_][A-Za-z0-9_]*)\s*=\s*"?(.*?)"?\s*$', line)
        if match:
            values[match.group(1)] = match.group(2)
    return values

def check_privilege(package, text):
    privilege = json.loads(text)
    if privilege.get("defaults", {}).get("run-as") != "package":
        fail(package, "privilege must run as the package user")
    if "root" in text or "system" in text:
        fail(package, "privilege must not mention root or system")

def check_script(package, name, data, mode):
    if not data.startswith(b"#!"):
        fail(package, f"{name} has no #! line")
    if mode & 0o111 == 0:
        fail(package, f"{name} is not executable")

def check_spk(path):
    package = path.rsplit("/", 1)[-1]
    match = re.match(r"PalveniNode-(x86_64|armv8)-(\d+\.\d+\.\d+)-(\d+)\.spk$", package)
    if not match:
        return fail(package, "name is not PalveniNode-<arch>-<version>-<build>.spk")
    arch, version, build = match.groups()
    with tarfile.open(path, "r:") as spk:
        found = members(spk)
        for needed in ["INFO", "package.tgz", "LICENSE", "PACKAGE_ICON.PNG", "PACKAGE_ICON_256.PNG",
                       "conf/privilege", "conf/resource", "scripts/postinst", "scripts/start-stop-status",
                       "scripts/postuninst", "scripts/preinst", "scripts/preuninst", "scripts/preupgrade",
                       "scripts/postupgrade", "WIZARD_UIFILES/install_uifile",
                       "WIZARD_UIFILES/install_uifile_chs", "WIZARD_UIFILES/install_uifile_cht",
                       "WIZARD_UIFILES/uninstall_uifile"]:
            if needed not in found:
                fail(package, f"missing {needed}")
        info = key_values(read(spk, found["INFO"]).decode())
        for field in ["package", "version", "os_min_ver", "description", "arch", "maintainer"]:
            if not info.get(field):
                fail(package, f"INFO lacks {field} (required since DSM 7)")
        if info.get("package") != "PalveniNode":
            fail(package, "INFO package is not PalveniNode")
        if info.get("version") != f"{version}-{build}":
            fail(package, f"INFO version {info.get('version')} does not match the name")
        if info.get("arch") != arch:
            fail(package, f"INFO arch {info.get('arch')} does not match the name")
        os_min = re.match(r"(\d+)\.(\d+)-(\d+)$", info.get("os_min_ver", ""))
        if not os_min or (int(os_min.group(1)), int(os_min.group(3))) < (7, 40000):
            fail(package, "os_min_ver must be at least 7.0-40000")
        for field, value in [("dsmuidir", "ui"), ("dsmappname", "com.palveni.node"), ("adminport", "7272")]:
            if info.get(field) != value:
                fail(package, f"INFO {field} should be {value}")
        inner = read(spk, found["package.tgz"])
        if info.get("checksum") != hashlib.md5(inner).hexdigest():
            fail(package, "INFO checksum is not the MD5 of package.tgz")
        check_privilege(package, read(spk, found["conf/privilege"]).decode())
        resource = json.loads(read(spk, found["conf/resource"]))
        if resource.get("port-config", {}).get("protocol-file") != "ui/PalveniNode.sc":
            fail(package, "conf/resource port-config does not name ui/PalveniNode.sc")
        for name, member in found.items():
            if name.startswith("scripts/") and member.isfile():
                check_script(package, name, read(spk, member), member.mode)
            if name.startswith("WIZARD_UIFILES/") and member.isfile():
                wizard = json.loads(read(spk, member))
                keys = [sub["key"] for step in wizard for item in step["items"] for sub in item["subitems"]]
                if not all(key.startswith("wizard_") for key in keys):
                    fail(package, f"{name}: keys must start with wizard_")
        for icon, size in [("PACKAGE_ICON.PNG", 64), ("PACKAGE_ICON_256.PNG", 256)]:
            if png_size(read(spk, found[icon])) != (size, size):
                fail(package, f"{icon} must be {size}x{size}")
        with tarfile.open(fileobj=io.BytesIO(inner), mode="r:xz") as tgz:
            files = members(tgz)
            binary = read(tgz, files["bin/palveni-node"])
            want = {"x86_64": "x86_64", "armv8": "aarch64"}[arch]
            if machine(binary) != want:
                fail(package, f"bin/palveni-node is {machine(binary)}, not {want}")
            if files["bin/palveni-node"].mode & 0o111 == 0 or files["bin/paln"].mode & 0o111 == 0:
                fail(package, "bin/ programs must be executable")
            config = json.loads(read(tgz, files["ui/config"]))
            entry = config[".url"]["com.palveni.node"]
            if entry.get("port") != "7272" or entry.get("allUsers") is not False:
                fail(package, "ui/config: port 7272, administrators only")
            if "ui/PalveniNode.sc" not in files:
                fail(package, "ui/PalveniNode.sc missing")
            for size in [16, 24, 32, 48, 64, 72, 256]:
                icon = files.get(f"ui/images/icon_{size}.png")
                if not icon or png_size(read(tgz, icon)) != (size, size):
                    fail(package, f"ui/images/icon_{size}.png must be {size}x{size}")

def check_fpk(path):
    package = path.rsplit("/", 1)[-1]
    match = re.match(r"palveninode_(\d+\.\d+\.\d+)_(x86|arm)\.fpk$", package)
    if not match:
        return fail(package, "name is not palveninode_<version>_<x86|arm>.fpk")
    version, platform = match.groups()
    with tarfile.open(path, "r:gz") as fpk:
        found = members(fpk)
        scripts = ["main", "install_init", "install_callback", "upgrade_init", "upgrade_callback",
                   "uninstall_init", "uninstall_callback", "config_init", "config_callback"]
        for needed in ["manifest", "app.tgz", "ICON.PNG", "ICON_256.PNG", "config/privilege",
                       "config/resource", "wizard/install", "wizard/uninstall"] + [f"cmd/{s}" for s in scripts]:
            if needed not in found:
                fail(package, f"missing {needed}")
        manifest = key_values(read(fpk, found["manifest"]).decode())
        expected = {"appname": "palveninode", "version": version, "platform": platform,
                    "desktop_uidir": "ui", "desktop_applaunchname": "palveninode.main",
                    "source": "thirdparty"}
        for field, value in expected.items():
            if manifest.get(field) != value:
                fail(package, f"manifest {field} should be {value}, not {manifest.get(field)}")
        if not re.match(r"\d+\.\d+\.\d+$", manifest.get("os_min_version", "")):
            fail(package, "manifest lacks os_min_version (the gateway needs 1.1.3100)")
        app = read(fpk, found["app.tgz"])
        if manifest.get("checksum") != hashlib.md5(app).hexdigest():
            fail(package, "manifest checksum is not the MD5 of app.tgz")
        check_privilege(package, read(fpk, found["config/privilege"]).decode())
        json.loads(read(fpk, found["config/resource"]))
        for name, member in found.items():
            if name.startswith("cmd/") and member.isfile():
                check_script(package, name, read(fpk, member), member.mode)
            if name.startswith("wizard/") and member.isfile():
                wizard = json.loads(read(fpk, member))
                fields = [item["field"] for step in wizard for item in step["items"] if "field" in item]
                if not all(field.startswith("wizard_") for field in fields):
                    fail(package, f"{name}: fields must start with wizard_")
        for icon, size in [("ICON.PNG", 64), ("ICON_256.PNG", 256)]:
            if png_size(read(fpk, found[icon])) != (size, size):
                fail(package, f"{icon} must be {size}x{size}")
        with tarfile.open(fileobj=io.BytesIO(app), mode="r:gz") as tgz:
            files = members(tgz)
            binary = read(tgz, files["bin/palveni-node"])
            want = {"x86": "x86_64", "arm": "aarch64"}[platform]
            if machine(binary) != want:
                fail(package, f"bin/palveni-node is {machine(binary)}, not {want}")
            entry = json.loads(read(tgz, files["ui/config"]))[".url"]["palveninode.main"]
            if entry.get("gatewaySocket") != "app.sock" or entry.get("gatewayPrefix") != "/app/palveninode":
                fail(package, "ui/config must register the gateway at /app/palveninode on app.sock")
            if entry.get("allUsers") is not False or entry.get("control", {}).get("accessPerm") != "readonly":
                fail(package, "ui/config: administrators only")
            for size in [64, 256]:
                icon = files.get(f"ui/images/icon_{size}.png")
                if not icon or png_size(read(tgz, icon)) != (size, size):
                    fail(package, f"ui/images/icon_{size}.png must be {size}x{size}")

def check_tarball(path):
    package = path.rsplit("/", 1)[-1]
    match = re.match(r"palveni-node-(\d+\.\d+\.\d+)-(linux-x86_64|linux-aarch64|macos-universal)\.tar\.gz$", package)
    if not match:
        return fail(package, "name is not palveni-node-<version>-<platform>.tar.gz")
    version, platform = match.groups()
    top = f"palveni-node-{version}-{platform}"
    with tarfile.open(path, "r:gz") as archive:
        found = members(archive)
        for needed in ["palveni-node", "paln", "README.txt", "LICENSE", "node.toml"]:
            if f"{top}/{needed}" not in found:
                fail(package, f"missing {top}/{needed}")
        paln = found.get(f"{top}/paln")
        if paln and not (paln.issym() and paln.linkname == "palveni-node"):
            fail(package, "paln must link to palveni-node")
        binary = read(archive, found[f"{top}/palveni-node"])
        want = {"linux-x86_64": "x86_64", "linux-aarch64": "aarch64", "macos-universal": "universal"}[platform]
        if machine(binary) != want:
            fail(package, f"palveni-node is {machine(binary)}, not {want}")
        if platform.startswith("linux") and f"{top}/palveni-node.service" not in found:
            fail(package, "missing the systemd unit")

checked = 0
for path in sys.argv[1:]:
    if path.endswith(".spk"):
        check_spk(path)
    elif path.endswith(".fpk"):
        check_fpk(path)
    elif path.endswith(".tar.gz"):
        check_tarball(path)
    else:
        continue
    checked += 1
    print(f"checked {path}")
if not checked:
    sys.exit("no packages given")
if problems:
    print("\n".join(problems), file=sys.stderr)
    sys.exit(1)
print(f"{checked} package(s) look right")
PY
