#!/usr/bin/env python3
"""Package an already built companion, Node distribution and production DSH deploy."""
import argparse
import gzip
import os
from pathlib import Path
import shutil
import stat
import tarfile
import tempfile
import zipfile


def notices(directory):
    return sorted(p for p in directory.iterdir() if p.is_file() and
                  p.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "THIRD_PARTY_NOTICES")))


def package(args):
    windows = args.platform == "windows"
    ext = ".exe" if windows else ""
    entries = {}

    def add(name, source, executable=False):
        if not source.is_file():
            raise ValueError(f"Missing input: {source}")
        if name in entries:
            raise ValueError(f"Duplicate archive member: {name}")
        entries[name] = (source, 0o755 if executable else 0o644, None)

    for binary in ("openanimates", "openanimates-desktop", "openanimates-telegram", "openanimates-packages"):
        add(binary + ext, args.rust_dir / (binary + ext), True)
    for name in ("LICENSE", "README.md"):
        add(name, Path(__file__).resolve().parents[1] / name)
    for f in notices(args.rust_dir):
        add("licenses/rust/" + f.name, f)
    if args.rust_notices:
        add("licenses/rust/THIRD-PARTY.txt", args.rust_notices)

    node_path = "node.exe" if windows else "bin/node"
    add("runtime/node/" + node_path, args.node_dir / node_path, True)
    node_notices = notices(args.node_dir)
    if not any(f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING")) for f in node_notices):
        raise ValueError("Supply the unpacked Node distribution with its license.")
    for f in node_notices:
        add("runtime/node/" + f.name, f)

    modules = (args.dsh_dir / "node_modules").resolve(strict=True)
    sdk = modules / "@deepseek-ai/dsh"
    if not (sdk / "lib/bin.js").is_file():
        raise ValueError("Missing production @deepseek-ai/dsh/lib/bin.js.")
    inherited = notices(args.dsh_dir)
    for f in inherited:
        add("runtime/dsh/" + f.name, f)
    extra = []
    if args.dsh_license:
        extra = notices(args.dsh_license) if args.dsh_license.is_dir() else [args.dsh_license]
        for f in extra:
            add("runtime/dsh/licenses/" + f.name, f)
    if not (args.dsh_license and args.dsh_license.is_file()) and not any(f.name.upper().startswith(("LICENSE","LICENCE","COPYING")) for f in inherited + extra + notices(sdk)):
        raise ValueError("Supply the upstream DSH license with --dsh-license FILE_OR_DIRECTORY.")

    def walk(directory):
        for src in sorted(directory.iterdir()):
            name = src.name
            if src.relative_to(modules).as_posix()==".pnpm/lock.yaml":
                continue
            if (name in {".bin", ".git", ".cache", ".npmrc", ".env", ".pnpm-store", ".modules.yaml",
                         ".pnpm-workspace-state-v1.json", "openanimates-profile.json"}
                or name.startswith(".env.") or src.suffix.lower() in {".vrm",".glb",".gltf",".me",".unity3d",".pem",".pfx"}):
                continue
            dest = "runtime/dsh/node_modules/" + src.relative_to(modules).as_posix()
            if src.is_symlink():
                target = src.resolve(strict=True)
                if not target.is_relative_to(modules):
                    raise ValueError(f"SDK link leaves production node_modules: {src.relative_to(modules)}")
                if any(part.startswith(".env") or part in {".npmrc", ".git", ".cache", ".modules.yaml", ".pnpm-workspace-state-v1.json"} for part in target.relative_to(modules).parts) or target.suffix.lower() in {".vrm",".glb",".gltf",".me",".unity3d",".pem",".pfx"}:
                    raise ValueError(f"SDK link targets a private or excluded entry: {src.relative_to(modules)}")
                if windows and target.is_dir():
                    raise ValueError("For Windows ZIP supply a hoisted production node_modules with ordinary directories.")
                if windows:
                    add(dest, target, os.access(target, os.X_OK))
                else:
                    entries[dest] = (src, 0o777, Path(os.path.relpath(target, src.parent)).as_posix())
            elif src.is_dir():
                entries[dest] = (src, 0o755, "")
                walk(src)
            elif src.is_file():
                add(dest, src, bool(src.stat().st_mode & 0o111))
            else:
                raise ValueError(f"Unsupported filesystem entry: {src.relative_to(modules)}")
    walk(modules)
    for name, (src, _, link) in entries.items():
        if link and "runtime/dsh/node_modules/" + src.resolve().relative_to(modules).as_posix() not in entries:
            raise ValueError(f"SDK link targets an excluded entry: {name}")

    # Write beside the output and publish only a complete archive; never replace an existing one.
    with tempfile.TemporaryDirectory(dir=args.out.parent) as tmp:
        archive = Path(tmp) / "archive"
        if windows:
            with zipfile.ZipFile(archive,"w",compression=zipfile.ZIP_DEFLATED,allowZip64=True) as z:
                for name,(src, mode, link) in sorted(entries.items()):
                    if link == "":
                        continue
                    entry = zipfile.ZipInfo(name,(1980,1,1,0,0,0))
                    entry.create_system = 3
                    entry.external_attr = (stat.S_IFREG | mode) << 16
                    entry.compress_type = zipfile.ZIP_DEFLATED
                    with src.open("rb") as data, z.open(entry,"w",force_zip64=True) as out:
                        shutil.copyfileobj(data,out)
        else:
            with archive.open("wb") as f, gzip.GzipFile(filename="",mode="wb",fileobj=f,mtime=0) as gz, tarfile.open(fileobj=gz,mode="w|") as tar:
                for name,(src, mode, link) in sorted(entries.items()):
                    entry = tarfile.TarInfo(name)
                    entry.mode = mode
                    if link is not None:
                        entry.type = tarfile.SYMTYPE if link else tarfile.DIRTYPE
                        entry.linkname = link
                        tar.addfile(entry)
                    else:
                        entry.size = src.stat().st_size
                        with src.open("rb") as data:
                            tar.addfile(entry,data)
        os.link(archive,args.out)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--platform",choices=["linux","macos","windows"],required=True)
    for key in ["rust-dir","node-dir","dsh-dir","out"]:
        parser.add_argument("--" + key,type=Path,required=True)
    parser.add_argument("--dsh-license",type=Path)
    parser.add_argument("--rust-notices",type=Path)
    try:
        package(parser.parse_args())
    except (OSError,ValueError) as exc:
        parser.exit(1,f"{exc}\n")
