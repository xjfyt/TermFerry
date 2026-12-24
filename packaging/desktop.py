#!/usr/bin/env python3
"""Package a native release. Run at the repository root after cargo build --release."""

import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import platform
import plistlib
import shutil
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory
import time
from urllib.request import urlopen
import zipfile


ROOT = Path(__file__).resolve().parents[1]


@contextmanager
def build_directory():
    directory = TemporaryDirectory(prefix="termferry-")
    try:
        yield Path(directory.name)
    finally:
        # Windows on ARM can keep the emulated Inno compiler DLL mapped briefly.
        for delay in (0.1, 0.2, 0.5, 1, 2, 4):
            try:
                directory.cleanup()
                break
            except PermissionError:
                if sys.platform != "win32":
                    raise
                time.sleep(delay)
        else:
            directory.cleanup()


def run(*cmd):
    subprocess.run(cmd, check=True)


def output(*cmd):
    return subprocess.check_output(cmd, text=True).strip()


def expect(ok, message):
    if not ok:
        raise SystemExit(message)


def package_macos(src, work, destination, name, version):
    bundle = work / "image" / "TermFerry.app"
    exe = bundle / "Contents/MacOS/TermFerry"
    resources = bundle / "Contents/Resources"
    exe.parent.mkdir(parents=True)
    resources.mkdir()
    shutil.copy2(src, exe)
    shutil.copy2(ROOT / "assets/LICENSE-LUCIDE", resources / "LICENSE-LUCIDE.txt")
    shutil.copy2(ROOT / "assets/LICENSE-SourceCodePro", resources / "LICENSE-SourceCodePro.txt")
    shutil.copy2(ROOT / "LICENSE", resources / "LICENSE.txt")
    iconset = work / "TermFerry.iconset"
    iconset.mkdir()
    for size in (16, 32, 128, 256, 512):
        for factor in (1, 2):
            pixels = str(size * factor)
            target = iconset / f"icon_{size}x{size}{'@2x' if factor == 2 else ''}.png"
            run("sips", "-z", pixels, pixels, ROOT / "assets/TermFerry.png", "--out", target)
    run("iconutil", "-c", "icns", iconset, "-o", resources / "TermFerry.icns")
    with (bundle / "Contents/Info.plist").open("wb") as fp:
        plistlib.dump({
            "CFBundleName": "TermFerry",
            "CFBundleDisplayName": "TermFerry",
            "CFBundleExecutable": exe.name,
            "CFBundleIdentifier": "io.github.xjfyt.TermFerry",
            "CFBundleVersion": version.split("-")[0],
            "CFBundleShortVersionString": version.split("-")[0],
            "CFBundleInfoDictionaryVersion": "6.0",
            "CFBundlePackageType": "APPL",
            "CFBundleIconFile": "TermFerry.icns",
            "CFBundleLocalizations": ["en", "zh-Hans"],
            "NSHighResolutionCapable": True,
            # SSH-hosted HTTP applications in WKWebView only. Preserve ATS
            # defaults for the updater, account and sync network clients.
            "NSAppTransportSecurity": {"NSAllowsArbitraryLoadsInWebContent": True},
            "LSApplicationCategoryType": "public.app-category.developer-tools",
        }, fp)
    run("plutil", "-lint", bundle / "Contents/Info.plist")
    archive = destination / f"{name}.app.zip"
    run("ditto", "-c", "-k", "--keepParent", bundle, archive)
    run("ditto", "-x", "-k", archive, work / "check")
    extracted = work / "check" / exe.relative_to(bundle.parent)
    expect(output("lipo", "-archs", extracted) == "arm64", "Expected a native arm64 Mach-O")
    run("otool", "-L", extracted)
    (bundle.parent / "Applications").symlink_to("/Applications")
    dmg = destination / f"{name}.dmg"
    run("hdiutil", "create", "-volname", "TermFerry", "-srcfolder", bundle.parent,
        "-format", "UDZO", dmg)
    run("hdiutil", "verify", dmg)


def portable_inno(work):
    # Use the same x86 compiler on both runners. The installed app is native.
    installer = work / "innosetup-7.1.1-x86.exe"
    url = f"https://github.com/jrsoftware/issrc/releases/download/is-7_1_1/{installer.name}"
    with urlopen(url, timeout=90) as response, installer.open("wb") as fp:
        shutil.copyfileobj(response, fp)
    expect(hashlib.sha256(installer.read_bytes()).hexdigest() ==
           "03446e46f5da932e408881168c01afc59cc667cb5bc927d839c5526ace5cc0d3",
           "Inno Setup compiler installer checksum mismatch")
    tools = work / "inno"
    run(installer, "/CURRENTUSER", "/PORTABLE=1", "/VERYSILENT", "/SUPPRESSMSGBOXES",
        "/NORESTART", "/NOICONS", "/SP-", f"/DIR={tools}")
    return tools / "ISCC.exe"


def windows_runtime(arch):
    """Only use the toolchain's distributable CRT, never a system or debug DLL."""
    vswhere = Path(os.environ["ProgramFiles(x86)"]) / "Microsoft Visual Studio/Installer/vswhere.exe"
    found = subprocess.check_output(
        [vswhere, "-latest", "-products", "*", "-utf8", "-find",
         rf"VC\Redist\MSVC\14.*\{arch}\Microsoft.VC*.CRT\msvcp140.dll"], encoding="utf-8-sig")
    candidates = [Path(line).parent for line in found.splitlines() if line.strip()]
    expect(candidates, f"Missing Visual Studio {arch} VC Redist CRT")
    crt = max(candidates, key=lambda p: tuple(map(int, p.parent.parent.name.split("."))))
    files = [crt / "msvcp140.dll", crt / "vcruntime140.dll"]
    # The ARM64 redist directory can also contain the x64 compatibility DLL.
    if arch == "x64":
        files.append(crt / "vcruntime140_1.dll")
    return files


def verify_pe(path, arch):
    with path.open("rb") as fp:
        expect(fp.read(2) == b"MZ", f"Missing DOS header in {path.name}")
        fp.seek(0x3C)
        fp.seek(struct.unpack("<I", fp.read(4))[0])
        expect(fp.read(4) == b"PE\0\0", f"Missing PE header in {path.name}")
        target = struct.unpack("<H", fp.read(2))[0]
        print(f"{path.name} PE Machine: {target:#06x}")
        expect(target == {"arm64": 0xAA64, "x64": 0x8664}[arch], f"Wrong PE architecture in {path.name}")


def package_windows(src, work, destination, name, arch, version, iscc):
    archive = work / f"{name}.zip"
    runtime = windows_runtime(arch)
    with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as z:
        z.write(src, "TermFerry/TermFerry.exe")
        for dll in runtime:
            z.write(dll, f"TermFerry/{dll.name}")
        z.write(ROOT / "assets/LICENSE-LUCIDE", "TermFerry/LICENSE-LUCIDE.txt")
        z.write(ROOT / "assets/LICENSE-SourceCodePro", "TermFerry/LICENSE-SourceCodePro.txt")
        z.write(ROOT / "LICENSE", "TermFerry/LICENSE.txt")
        z.write(ROOT / "assets/TermFerry.ico", "TermFerry/TermFerry.ico")
    with zipfile.ZipFile(archive) as z:
        z.extractall(work)
    payload = work / "TermFerry"
    verify_pe(payload / "TermFerry.exe", arch)
    for dll in runtime:
        verify_pe(payload / dll.name, arch)
    setup = work / f"{name}.setup.exe"
    run(iscc, "--quiet", f"--output-dir={work}", f"-f{setup.stem}",
        f"-dPayload={payload}", f"-dAppVersion={version}",
        f"-dFileVersion={version.split('-')[0].split('+')[0]}.0",
        f"-dTargetArch={'x64os' if arch == 'x64' else 'arm64'}", ROOT / "packaging/windows.iss")
    expect(setup.is_file() and setup.stat().st_size > 0, "Missing Windows installer")
    for artifact in (setup, archive):
        shutil.move(artifact, destination / artifact.name)


def package_linux(src, work, destination, name, version):
    stage = work / "root"
    files = {
        "usr/bin/termferry": src,
        "usr/share/applications/io.github.xjfyt.TermFerry.desktop": ROOT / "packaging/TermFerry.desktop",
        "usr/share/icons/hicolor/1024x1024/apps/termferry.png": ROOT / "assets/TermFerry.png",
        "usr/share/doc/termferry/LICENSE-LUCIDE": ROOT / "assets/LICENSE-LUCIDE",
        "usr/share/doc/termferry/LICENSE-SourceCodePro": ROOT / "assets/LICENSE-SourceCodePro",
        "usr/share/doc/termferry/copyright": ROOT / "LICENSE",
    }
    for target, source in files.items():
        (stage / target).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source, stage / target)
    archive = destination / f"{name}.tar.gz"
    run("tar", "-czf", archive, "-C", stage, "usr")
    run("tar", "-tzf", archive)
    control = stage / "DEBIAN/control"
    control.parent.mkdir()
    control.write_text(f"""Package: termferry
Version: {version}
Section: net
Priority: optional
Architecture: amd64
Maintainer: TermFerry <53966284+xjfyt@users.noreply.github.com>
Depends: libc6 (>= 2.39), libgcc-s1, libstdc++6, libfontconfig1, libx11-6, libxcb1, libwayland-client0, libxkbcommon0, libxkbcommon-x11-0, libvulkan1, libdbus-1-3, libssl3t64, ca-certificates
Recommends: fonts-noto-cjk, gnome-keyring, mesa-vulkan-drivers
Description: TermFerry native SSH and SFTP client
""", encoding="utf-8")
    deb = destination / f"{name}.deb"
    run("dpkg-deb", "--root-owner-group", "--build", stage, deb)
    run("dpkg-deb", "--info", deb)
    run("dpkg-deb", "-x", deb, work / "check")
    for item in files:
        expect((work / "check" / item).is_file(), f"Missing {item} in DEB")
    exe = work / "check/usr/bin/termferry"
    with exe.open("rb") as fp:
        header = fp.read(20)
    expect(header[:6] == b"\x7fELF\x02\x01" and header[18:20] == b"\x3e\0", "Expected x86-64 ELF")
    deps = output("ldd", exe)
    print(deps)
    expect("not found" not in deps, "Missing runtime libraries")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", default="dist/desktop")
    parser.add_argument("--arch", choices=["arm64", "x64"])
    parser.add_argument("--bin", type=Path, help="Override the path to the native release executable")
    compiler = parser.add_mutually_exclusive_group()
    compiler.add_argument("--iscc", type=Path, help="Path to Inno Setup 7.1.1 ISCC.exe (Windows)")
    compiler.add_argument("--fetch-inno", action="store_true",
                          help="Download and run the pinned portable Inno Setup compiler (Windows)")
    args = parser.parse_args()
    os.chdir(ROOT)
    target_os = {"linux": "linux", "darwin": "macos", "win32": "windows"}[sys.platform]
    arch = {"arm64": "arm64", "aarch64": "arm64", "amd64": "x64", "x86_64": "x64"}[platform.machine().lower()]
    if args.arch:
        arch = args.arch  # The Python installed on Windows on ARM can itself be emulated.
    # Cargo writes UTF-8 even when Windows uses a different locale for subprocesses.
    meta = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--no-deps"]))
    version = next(p["version"] for p in meta["packages"] if p["name"] == "termferry-desktop")
    commit = os.getenv("GITHUB_SHA") or output("git", "rev-parse", "HEAD")
    name = f"TermFerry-{version}-{target_os}-{arch}-{commit[:8]}"
    exe = "termferry-desktop" + (".exe" if target_os == "windows" else "")
    src = args.bin or (Path(meta["target_directory"]) / "release" / exe)
    expect(src.is_file(), f"Missing release binary: {src}")
    destination = Path(args.out).resolve()
    destination.mkdir(exist_ok=True, parents=True)
    expect(not list(destination.glob(name + ".*")), "Output files already exist. Choose --out for a new build.")
    with build_directory() as work:
        if target_os == "windows":
            iscc = portable_inno(work) if args.fetch_inno else args.iscc or shutil.which("ISCC.exe")
            expect(iscc and Path(iscc).is_file(), "Inno Setup not found. Use --iscc PATH or --fetch-inno.")
            package_windows(src, work, destination, name, arch, version, iscc)
        elif target_os == "macos":
            expect(arch == "arm64", "Only Apple Silicon is supported")
            package_macos(src, work, destination, name, version)
        else:
            expect(arch == "x64", "Only x64 Linux is supported")
            package_linux(src, work, destination, name, version)
    info = dict(commit=commit, version=version, platform=target_os, architecture=arch,
                rust=output("rustc", "-vV"), runner=os.getenv("ImageVersion"), signed=False)
    (destination / f"{name}.json").write_text(json.dumps(info, indent=2) + "\n", encoding="utf-8")
    with (destination / f"{name}-SHA256SUMS").open("w", encoding="utf-8", newline="\n") as sums:
        for path in sorted(destination.glob(name + ".*")):
            with path.open("rb") as fp:
                digest = hashlib.sha256()
                for chunk in iter(lambda: fp.read(1024 * 1024), b""):
                    digest.update(chunk)
            sums.write(f"{digest.hexdigest()}  {path.name}\n")


if __name__ == "__main__":
    main()
