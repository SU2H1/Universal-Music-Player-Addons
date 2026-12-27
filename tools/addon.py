#!/usr/bin/env python3
"""Checks the add-ons of this repository, collects their built files and publishes them.

  addon.py plan                         which add-ons there are and which have to be published
  addon.py prepare                      runs every add-on's prepare.py (what it fetches for its build)
  addon.py collect --platform P         the built libraries of target/release, checked, into out/
  addon.py publish --files DIR          a GitHub release per new version, and index.json

An add-on is a folder of addons/ with a Rust crate.  Its Cargo.toml says which player it needs:

  [package.metadata.addon]
  player = "2.41.0"                     the oldest version of the player it works in
  platforms = ["windows-x64", ...]      only when it is not made for every computer
  phone = "1.17.0"                      only when it is made for the player's Android app as well:
                                        the oldest version of the app it works in

Everything else in index.json comes from the add-on itself: `collect` loads the built library
as the player does and reads its description.  A library built for another kind of processor
cannot be loaded, so `--loadable DIR` names the same ones built for this computer.  Standard
library only (Python 3.11 or newer).
"""

import argparse
import ctypes
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REPOSITORY = "SU2H1/Universal-Music-Player-Addons"
INDEX = ROOT / "index.json"
API_VERSION = 1
# what the player's add-on browser takes (rust/crates/core/src/addonindex.rs and addons.rs)
MAX_FILE_BYTES = 192 << 20
ID = re.compile(r"[a-z0-9][a-z0-9._-]{0,63}")
VERSION = re.compile(r"\d+(\.\d+){1,2}")
COMPUTERS = {"windows-x64": ("", ".dll"), "macos-arm64": ("lib", ".dylib"),
             "linux-x64": ("lib", ".so"), "linux-arm64": ("lib", ".so")}
PHONE = "android-arm64"
PLATFORMS = {**COMPUTERS, PHONE: ("lib", ".so")}
MAX_GLIBC = (2, 28)
MAX_MACOS = (12, 0)
# what every Android phone from the app's oldest version (8.0) on has for a library to use
PHONE_HAS = {"libc.so", "libm.so", "libdl.so", "liblog.so", "libandroid.so", "libaaudio.so"}


class Problem(Exception):
    """What is wrong, as a sentence for the log."""


def numbers(version):
    return tuple(int(n) for n in version.split("."))


def addons(root=ROOT):
    """Every add-on of addons/, sorted by its folder's name."""
    out = []
    for manifest in sorted((root / "addons").glob("*/Cargo.toml")):
        name = manifest.parent.name
        cargo = tomllib.loads(manifest.read_text(encoding="utf-8"))
        package = cargo["package"]
        meta = package.get("metadata", {}).get("addon", {})
        version, player = package.get("version"), meta.get("player", "")
        phone = meta.get("phone", "")
        platforms = meta.get("platforms", list(COMPUTERS))
        if not re.fullmatch(r"[a-z0-9][a-z0-9-]*", name):
            raise Problem(f"addons/{name}: a folder's name has only lower-case letters, digits and hyphens.")
        if not isinstance(version, str) or not VERSION.fullmatch(version):
            raise Problem(f"addons/{name}: Cargo.toml needs a version of its own, such as 1.0.0.")
        if not VERSION.fullmatch(player):
            raise Problem(f'addons/{name}: Cargo.toml needs player = "X.Y.Z" under [package.metadata.addon].')
        if not platforms or set(platforms) - set(COMPUTERS):
            raise Problem(f"addons/{name}: platforms can be {', '.join(COMPUTERS)}.")
        if phone and not VERSION.fullmatch(phone):
            raise Problem(f'addons/{name}: phone = "X.Y.Z" names the oldest version of the Android app it works in.')
        library = cargo.get("lib", {}).get("name") or package["name"].replace("-", "_")
        out.append({"name": name, "version": version, "player": player, "phone": phone, "package": package["name"],
                    "platforms": platforms + [PHONE] * bool(phone), "library": library})
    return out


def read_index(text):
    index = json.loads(text)
    if index.get("format") != "universal-music-player-addons" or index.get("version") != 1:
        raise Problem("index.json is not a list of add-ons.")
    return index


def tag_of(addon):
    return f"{addon['name']}-v{addon['version']}"


def listed(index, addon):
    """Whether index.json already holds this version of the add-on."""
    return any(f"/releases/download/{tag_of(addon)}/" in f["url"]
               for e in index["addons"] for f in e["files"].values())


def file_name(addon, platform):
    return f"{addon['name']}-{addon['version']}-{platform}{PLATFORMS[platform][1]}"


def key_of(addon, platform):
    """The file's key in index.json.  The phone's app has versions of its own: a key with one says
    which it needs, and an app too old for add-ons that show something there passes it over."""
    return f"{platform} {addon['phone']}" if platform == PHONE else platform


def prepare():
    for script in sorted((ROOT / "addons").glob("*/prepare.py")):
        print(f"addons/{script.parent.name}: prepare.py", flush=True)
        subprocess.run([sys.executable, str(script)], check=True)


# ---- the built library -------------------------------------------------------------------

CALL = ctypes.CFUNCTYPE(ctypes.c_void_p, ctypes.c_void_p, ctypes.c_char_p)
FREE = ctypes.CFUNCTYPE(None, ctypes.c_void_p, ctypes.c_void_p)
LOG = ctypes.CFUNCTYPE(None, ctypes.c_void_p, ctypes.c_int32, ctypes.c_char_p)


class UmpHost(ctypes.Structure):
    _fields_ = [("api_version", ctypes.c_uint32), ("ctx", ctypes.c_void_p),
                ("call", CALL), ("free_string", FREE), ("log", LOG)]


class UmpAddon(ctypes.Structure):
    _fields_ = [("api_version", ctypes.c_uint32), ("state", ctypes.c_void_p), ("info", ctypes.c_char_p),
                ("handle", ctypes.c_void_p), ("free_string", ctypes.c_void_p), ("process", ctypes.c_void_p),
                ("close", ctypes.CFUNCTYPE(None, ctypes.c_void_p))]


def describe(path):
    """The description (`info`) of the add-on in `path`, loaded as the player loads it."""
    host = UmpHost(API_VERSION, None, CALL(lambda ctx, request: None), FREE(lambda ctx, text: None),
                   LOG(lambda ctx, level, message: print("  log:", (message or b"").decode("utf-8", "replace"))))
    main = ctypes.CDLL(str(path)).ump_addon_main
    main.argtypes, main.restype = [ctypes.POINTER(UmpHost)], ctypes.POINTER(UmpAddon)
    made = main(ctypes.byref(host))
    if not made:
        raise Problem(f"{path.name} refused to start.")
    addon = made.contents
    if addon.api_version != API_VERSION:
        raise Problem(f"{path.name} is made for version {addon.api_version} of the add-on interface, not {API_VERSION}.")
    info = json.loads(addon.info.decode("utf-8"))
    if addon.close:
        addon.close(addon.state)
    return info


def output_of(*command):
    return subprocess.run(command, check=True, capture_output=True, text=True, errors="replace").stdout


def check_system(path, platform):
    """The library runs on every system the player's own packages run on."""
    if platform.startswith("linux"):
        found = re.findall(r"GLIBC_(\d+(?:\.\d+)+)", output_of("objdump", "-T", str(path)))
        newest = max((numbers(v) for v in found), default=(0,))
        if newest > MAX_GLIBC:
            raise Problem(f"{path.name} needs glibc {'.'.join(map(str, newest))}; the player runs on 2.28.")
    elif platform.startswith("macos"):
        found = re.findall(r"\bminos (\d+(?:\.\d+)*)", output_of("otool", "-l", str(path)))
        if not found or max(numbers(v) for v in found) > MAX_MACOS:
            raise Problem(f"{path.name} needs macOS {', '.join(found) or '(unknown)'}; the player runs on 12.")
        # the build may come from an Intel Mac; an Apple Silicon one loads only its own code, signed
        archs = output_of("lipo", "-archs", str(path)).split()
        if archs != ["arm64"]:
            raise Problem(f"{path.name} is made for {', '.join(archs)}, not for arm64.")
        if subprocess.run(["codesign", "--verify", "--strict", str(path)]).returncode != 0:
            raise Problem(f"{path.name} is not signed, so Apple Silicon would refuse it.")
    elif platform == PHONE:
        told = output_of("readelf", "-hldW", str(path))
        if not re.search(r"Machine:\s+AArch64", told):
            raise Problem(f"{path.name} is not made for a phone's processor.")
        more = set(re.findall(r"\(NEEDED\).*\[(.+?)\]", told)) - PHONE_HAS
        if more:
            raise Problem(f"{path.name} needs {', '.join(sorted(more))}, which a phone does not have.")
        # (phones with pages of 16 KB load nothing that is laid out for smaller ones)
        steps = [int(a, 16) for a in re.findall(r"^\s+LOAD\s.*\s(0x[0-9a-f]+)$", told, re.M)]
        if not steps or min(steps) < 0x4000:
            raise Problem(f"{path.name} is not laid out for memory pages of 16 KB.")


def check_info(addon, info):
    where = f"addons/{addon['name']}"
    if not ID.fullmatch(info.get("id", "")):
        raise Problem(f"{where}: its id {info.get('id')!r} is not a valid one.")
    if not info.get("name", "").strip():
        raise Problem(f"{where}: its description has no name.")
    if info.get("version") != addon["version"]:
        raise Problem(f"{where}: it calls itself version {info.get('version')}, but its Cargo.toml says {addon['version']}.")


def collect(platform, out, target, loadable=None):
    out.mkdir(parents=True, exist_ok=True)
    prefix, ext = PLATFORMS[platform]
    for addon in addons():
        if platform not in addon["platforms"]:
            continue
        library = f"{prefix}{addon['library']}{ext}"
        built, loaded = target / library, (loadable or target) / library
        for path in (built, loaded):
            if not path.is_file():
                raise Problem(f"addons/{addon['name']}: {path} was not built (is its crate-type cdylib?).")
        info = describe(loaded)
        check_info(addon, info)
        check_system(built, platform)
        size = built.stat().st_size
        if size > MAX_FILE_BYTES:
            raise Problem(f"addons/{addon['name']}: {size} bytes is more than the 192 MB the player downloads.")
        copy = out / file_name(addon, platform)
        shutil.copyfile(built, copy)
        copy.with_name(copy.name + ".json").write_text(json.dumps(info, ensure_ascii=False), encoding="utf-8")
        print(f"{copy.name}: {info['name']} {info['version']} ({info['id']}), {size} bytes")


# ---- publishing --------------------------------------------------------------------------

def entry(addon, files):
    """The add-on's entry of index.json, from its files in the folder `files`."""
    infos, downloads = [], {}
    for platform in addon["platforms"]:
        path = files / file_name(addon, platform)
        data = path.read_bytes()
        infos.append(json.loads(path.with_name(path.name + ".json").read_text(encoding="utf-8")))
        downloads[key_of(addon, platform)] = {
            "url": f"https://github.com/{REPOSITORY}/releases/download/{tag_of(addon)}/{path.name}",
            "sha256": hashlib.sha256(data).hexdigest(), "size": len(data)}
    info = infos[0]
    if any(i["id"] != info["id"] for i in infos):
        raise Problem(f"addons/{addon['name']}: its files for different systems give different ids.")
    return {"id": info["id"], "name": info["name"], "version": addon["version"], "author": info.get("author", ""),
            "description": info.get("description", ""),
            "homepage": info.get("homepage") or f"https://github.com/{REPOSITORY}/tree/main/addons/{addon['name']}",
            "api": API_VERSION, "player": addon["player"], "files": downloads}


def with_entry(index, new):
    """`index` with the entry `new` in place of the one with its id, sorted by name."""
    entries = [e for e in index["addons"] if e["id"] != new["id"]] + [new]
    return {**index, "addons": sorted(entries, key=lambda e: e["name"].casefold())}


def notes(addon, new):
    phone = f" (on Android the app {addon['phone']} or newer)" if addon.get("phone") else ""
    text = (f"{new['description']}\n\nNeeds Universal Music Player {addon['player']} or newer{phone}. Install it in the player: "
            "**Settings → Add-ons → Browse add-ons…**\n")
    changes = ROOT / "addons" / addon["name"] / "CHANGES.md"
    if changes.is_file():
        # the part under this version's heading
        part = re.search(rf"^## {re.escape(addon['version'])}\b[^\n]*\n(.*?)(?=^## |\Z)",
                         changes.read_text(encoding="utf-8"), re.S | re.M)
        if part and part[1].strip():
            text += f"\n## What's new in {addon['version']}\n\n{part[1].strip()}\n"
    return text


def run(*command, **more):
    print("+", " ".join(command[:6]), flush=True)
    return subprocess.run(command, check=True, cwd=ROOT, **more)


def publish(files):
    """Runs in the workflow's publish job, on the newest main."""
    index = read_index(INDEX.read_text(encoding="utf-8"))
    commit = os.environ["GITHUB_SHA"]
    for addon in addons():
        if listed(index, addon):
            continue
        if not all((files / file_name(addon, p)).is_file() for p in addon["platforms"]):
            print(f"{tag_of(addon)} came to main after this run was started; its own run publishes it.")
            continue
        new = entry(addon, files)
        tag = tag_of(addon)
        paths = [str(files / file_name(addon, p)) for p in addon["platforms"]]
        exists = subprocess.run(["gh", "release", "view", tag], cwd=ROOT, capture_output=True).returncode == 0
        if exists:  # an earlier run stopped before it wrote the list
            run("gh", "release", "upload", tag, "--clobber", *paths)
        else:
            run("gh", "release", "create", tag, "--target", commit, "--title", f"{new['name']} {addon['version']}",
                "--notes", notes(addon, new), *paths)
        index = with_entry(index, new)
        INDEX.write_text(json.dumps(index, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        run("git", "add", "index.json")
        run("git", "commit", "-m", f"List {new['name']} {addon['version']}")
        run("git", "push", "origin", "HEAD:main")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("plan")
    commands.add_parser("prepare")
    c = commands.add_parser("collect")
    c.add_argument("--platform", choices=PLATFORMS, required=True)
    c.add_argument("--out", type=Path, default=ROOT / "out")
    c.add_argument("--target", type=Path, default=ROOT / "target" / "release")
    c.add_argument("--loadable", type=Path)
    p = commands.add_parser("publish")
    p.add_argument("--files", type=Path, required=True)
    args = parser.parse_args()
    try:
        if args.command == "plan":
            index = read_index(INDEX.read_text(encoding="utf-8"))
            every = addons()
            new = [tag_of(a) for a in every if not listed(index, a)]
            phone = [f"-p {a['package']}" for a in every if a["phone"]]
            print(f"any={str(bool(every)).lower()}\nnew={' '.join(new)}\nphone={' '.join(phone)}")
        elif args.command == "prepare":
            prepare()
        elif args.command == "collect":
            collect(args.platform, args.out, args.target, args.loadable)
        else:
            publish(args.files)
    except Problem as e:
        sys.exit(f"error: {e}")


if __name__ == "__main__":
    main()
