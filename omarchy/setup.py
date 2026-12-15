#!/usr/bin/env python3
"""Enable or restore Filum's per-user Omarchy integration."""

import argparse
import base64
import fcntl
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import stat
import subprocess
import sys
import tempfile


FILE_CHOOSER = "org.freedesktop.impl.portal.FileChooser"
MANAGER = "org.freedesktop.FileManager1"
PORTAL_SERVICE = "xdg-desktop-portal.service"
TEMPLATES = Path(__file__).resolve().parent


def user_dir(variable, default):
    value = Path(os.environ.get(variable, ""))
    return value if value.is_absolute() else Path.home() / default


def update_portals(contents):
    lines = contents.splitlines(keepends=True)
    newline = "\r\n" if "\r\n" in contents else "\n"
    assignment = f"{FILE_CHOOSER}=filum;gtk{newline}"
    preferred = False
    found_section = False
    replaced = False
    updated = []
    for line in lines:
        stripped = line.strip()
        if stripped.startswith("[") and stripped.endswith("]"):
            if preferred and not replaced:
                if not updated[-1].endswith("\n"):
                    updated[-1] += newline
                updated.append(assignment)
                replaced = True
            preferred = stripped == "[preferred]"
            found_section |= preferred
        if preferred and re.fullmatch(rf"{re.escape(FILE_CHOOSER)}\s*=.*", stripped):
            if not replaced:
                updated.append(assignment)
                replaced = True
        else:
            updated.append(line)
    if not replaced:
        if updated and not updated[-1].endswith("\n"):
            updated[-1] += newline
        if not found_section:
            updated.append(f"[preferred]{newline}")
            if not contents:
                updated.append(f"default=hyprland;gtk{newline}")
        updated.append(assignment)
    return "".join(updated)


def override_bindings(config, binary):
    hypr = config / "hypr"
    command = shlex.quote(str(binary))
    cwd = ' "$(omarchy-cmd-terminal-cwd)"'
    if (hypr / "hyprland.lua").is_file():
        path = hypr / "bindings.lua"
        block = (
            'o.rebind("SUPER + SHIFT + F", "File manager", ' + json.dumps(command, ensure_ascii=False) + ')\n'
            'o.rebind("SUPER + ALT + SHIFT + F", "File manager (cwd)", '
            + json.dumps(command + cwd, ensure_ascii=False) + ')\n'
        )
        return path, "\n-- Filum file manager\n" + block
    if (hypr / "hyprland.conf").is_file():
        return hypr / "bindings.conf", (
            "\n# Filum file manager\n"
            "unbind = SUPER SHIFT, F\n"
            "unbind = SUPER ALT SHIFT, F\n"
            f"bindd = SUPER SHIFT, F, File manager, exec, {command}\n"
            f"bindd = SUPER ALT SHIFT, F, File manager (cwd), exec, {command}{cwd}\n"
        )
    raise RuntimeError(f"Could not find the Omarchy Hyprland configuration in {hypr}.")


def read(path):
    try:
        return path.read_bytes()
    except FileNotFoundError:
        return None


def encode(contents):
    return None if contents is None else base64.b64encode(contents).decode("ascii")


def decode(contents):
    return None if contents is None else base64.b64decode(contents)


def atomic_write(path, data, mode):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as stream:
        temp = Path(stream.name)
        try:
            stream.write(data)
            stream.flush()
            os.fchmod(stream.fileno(), mode)
            os.replace(temp, path)
        finally:
            temp.unlink(missing_ok=True)


def snapshot(path, after):
    # Preserve dotfile symlinks by updating their ordinary file targets.
    path = path.resolve()
    before = read(path)
    mode = stat.S_IMODE(path.stat().st_mode) if before is not None else 0o644
    return {"path": str(path), "before": encode(before), "after": encode(after), "mode": mode}


def apply(entries, version):
    for entry in entries:
        path = Path(entry["path"])
        data = decode(entry[version])
        if data is None:
            path.unlink(missing_ok=True)
        else:
            atomic_write(path, data, entry["mode"])


def reload_session():
    subprocess.run(["systemctl", "--user", "restart", PORTAL_SERVICE], check=True)
    if os.environ.get("HYPRLAND_INSTANCE_SIGNATURE"):
        subprocess.run(["hyprctl", "reload"], check=True)


def call(bus_name, object_path, method, *args):
    return subprocess.check_output(
        ["gdbus", "call", "--session", "--timeout", "8", "--dest", bus_name,
         "--object-path", object_path, "--method", method, *args],
        text=True, stderr=subprocess.PIPE,
    )


def manager_status():
    try:
        bus = "org.freedesktop.DBus"
        path = "/org/freedesktop/DBus"
        call(bus, path, bus + ".StartServiceByName", MANAGER, "0")
        pid_output = call(bus, path, bus + ".GetConnectionUnixProcessID", MANAGER)
        pid = re.search(r"uint32 (\d+)", pid_output)
        if pid is None:
            raise RuntimeError(f"Could not read the FileManager1 owner PID: {pid_output}")
        args = Path(f"/proc/{pid[1]}/cmdline").read_bytes().split(b"\0")
        if b"--file-manager-service" in args and Path(os.fsdecode(args[0])).name == "filum":
            print(f"Filum owns {MANAGER} (PID {pid[1]}).")
            return True
        print(f"{MANAGER} is owned by {os.fsdecode(args[0])}. Log out and back in after changing the override.")
    except (OSError, subprocess.CalledProcessError, RuntimeError) as error:
        detail = getattr(error, "stderr", None) or str(error)
        print(f"Could not verify {MANAGER}. {detail.strip()}", file=sys.stderr)
    return False


def enable(binary, config, data, state):
    if state.exists():
        entries = json.loads(state.read_text())
        manager = data / "dbus-1" / "services" / f"{MANAGER}.service"
        expected = f"Exec={shlex.quote(str(binary))} --file-manager-service"
        if (
            expected.encode("utf-8") in (read(manager) or b"").splitlines()
            and all(encode(read(Path(entry["path"]))) == entry["after"] for entry in entries)
        ):
            print("Filum’s Omarchy integration is already enabled.")
            return
        raise RuntimeError(f"An existing Filum setup differs from the saved overrides at {state}.")
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise RuntimeError(f"Install Filum first. No executable at {binary}.")
    if "\n" in str(binary) or "\r" in str(binary):
        raise RuntimeError("The installation path contains a newline.")
    bindings, block = override_bindings(config, binary)
    bindings_text = (read(bindings) or b"").decode("utf-8")
    config_file = config / "xdg-desktop-portal" / "hyprland-portals.conf"
    config_text = (read(config_file) or b"").decode("utf-8")
    descriptor = TEMPLATES / "filum.portal"
    entries = [
        snapshot(config_file, update_portals(config_text).encode("utf-8")),
        snapshot(bindings, (bindings_text + block).encode("utf-8")),
        snapshot(data / "xdg-desktop-portal" / "portals" / descriptor.name, descriptor.read_bytes()),
    ]
    for template in sorted(TEMPLATES.glob("*.service")):
        activated = template.read_text().replace("@FILUM@", shlex.quote(str(binary)))
        entries.append(snapshot(data / "dbus-1" / "services" / template.name, activated.encode("utf-8")))
    atomic_write(state, json.dumps(entries, indent=2).encode("utf-8"), 0o600)
    try:
        apply(entries, "after")
        reload_session()
    except (OSError, subprocess.CalledProcessError):
        apply(entries, "before")
        reload_session()
        state.unlink()
        raise
    print("Enabled Filum’s Omarchy integration. Log out and back in to refresh D-Bus activation.")
    print("Run the status command after logging back in.")


def rollback(state):
    if not state.exists():
        raise RuntimeError("No Filum integration backup was found.")
    entries = json.loads(state.read_text())
    for entry in entries:
        current = encode(read(Path(entry["path"])))
        if current not in (entry["before"], entry["after"]):
            raise RuntimeError(f"{entry['path']} was edited after setup. Backup retained at {state}.")
    apply(entries, "before")
    reload_session()
    state.unlink()
    print("Restored the previous Omarchy configuration. Log out and back in to refresh D-Bus activation.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["enable", "rollback", "status"])
    parser.add_argument("--binary", type=Path, default=Path(os.environ.get("PREFIX", Path.home() / ".local")) / "bin/filum")
    args = parser.parse_args()
    if args.action == "status":
        return 0 if manager_status() else 1
    config = user_dir("XDG_CONFIG_HOME", ".config")
    data = user_dir("XDG_DATA_HOME", ".local/share")
    state = user_dir("XDG_STATE_HOME", ".local/state") / "filum" / "omarchy-backup.json"
    state.parent.mkdir(parents=True, exist_ok=True)
    with (state.parent / "omarchy.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if args.action == "enable":
            enable(args.binary.resolve(), config, data, state)
        else:
            rollback(state)
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, RuntimeError, ValueError, subprocess.CalledProcessError) as failure:
        sys.exit(f"Filum setup: {failure}")
