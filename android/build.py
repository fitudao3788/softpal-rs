"""Builds the player for Android with the tools of the Android SDK and NDK.

usage: uv run --no-project android/build.py [--install]

The app is signed with the debug key of this computer and lands in target/android.
"""

import os
import platform
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
HERE = ROOT / "android"
OUT = ROOT / "target" / "android"
APK = OUT / "softpal-rs.apk"
TARGET = "aarch64-linux-android"
LOWEST_API = 26
WINDOWS = os.name == "nt"


def run(*command, **more):
    subprocess.run([str(part) for part in command], check=True, **more)


def sdk_folder():
    standard = {
        "Windows": Path(os.environ.get("LOCALAPPDATA", "")) / "Android" / "Sdk",
        "Darwin": Path.home() / "Library" / "Android" / "sdk",
    }.get(platform.system(), Path.home() / "Android" / "Sdk")
    folder = Path(os.environ.get("ANDROID_HOME") or standard)
    if not folder.is_dir():
        sys.exit("Android SDK が見つかりません。ANDROID_HOME に場所を指定してください。")
    return folder


def newest(folder, what):
    """The newest version that has been released: previews have more than numbers in their names."""
    versions = {}
    for path in folder.glob("*"):
        try:
            versions[tuple(int(n) for n in path.name.removeprefix("android-").split("."))] = path
        except ValueError:
            continue
    if not versions:
        sys.exit(f"{what} が見つかりません。Android SDK に追加してください。")
    return versions[max(versions)]


def build_library(sdk):
    ndk = Path(os.environ.get("ANDROID_NDK_HOME") or newest(sdk / "ndk", "NDK"))
    tools = next((ndk / "toolchains" / "llvm" / "prebuilt").glob("*")) / "bin"
    suffix = ".cmd" if WINDOWS else ""
    clang = tools / f"{TARGET}{LOWEST_API}-clang{suffix}"
    key = TARGET.replace("-", "_")
    environment = os.environ | {
        f"CC_{key}": str(clang),
        f"CXX_{key}": str(tools / f"{TARGET}{LOWEST_API}-clang++{suffix}"),
        f"AR_{key}": str(tools / ("llvm-ar.exe" if WINDOWS else "llvm-ar")),
        f"CARGO_TARGET_{key.upper()}_LINKER": str(clang),
    }
    run("cargo", "build", "--release", "-p", "softpal-android", "--target", TARGET, cwd=ROOT, env=environment)
    library = OUT / "libsoftpal_android.so"
    strip = tools / ("llvm-strip.exe" if WINDOWS else "llvm-strip")
    built = ROOT / "target" / TARGET / "release" / "libsoftpal_android.so"
    run(strip, "--strip-unneeded", built, "-o", library)
    return library


def java_tool(jar, main, *arguments):
    run("java", "-cp", jar, main, *arguments)


def build_classes(tools, android):
    classes = OUT / "classes"
    shutil.rmtree(classes, ignore_errors=True)
    classes.mkdir()
    sources = sorted((HERE / "java").rglob("*.java"))
    run("javac", "--release", "11", "-encoding", "UTF-8", "-Xlint:-options", "-cp", android, "-d", classes, *sources)
    java_tool(
        tools / "lib" / "d8.jar",
        "com.android.tools.r8.D8",
        "--release",
        "--min-api",
        LOWEST_API,
        "--lib",
        android,
        "--output",
        OUT,
        *sorted(classes.rglob("*.class")),
    )
    return OUT / "classes.dex"


def debug_key():
    key = Path.home() / ".android" / "debug.keystore"
    if not key.exists():
        key.parent.mkdir(exist_ok=True)
        run(
            "keytool", "-genkeypair", "-keystore", key, "-storepass", "android", "-keypass", "android",
            "-alias", "androiddebugkey", "-dname", "CN=Android Debug,O=Android,C=US",
            "-keyalg", "RSA", "-keysize", "2048", "-validity", "10000",
        )  # fmt: skip
    return key


def pack(tools, android, library, classes):
    program = ".exe" if WINDOWS else ""
    plain, aligned = OUT / "plain.apk", OUT / "aligned.apk"
    run(tools / f"aapt2{program}", "link", "--manifest", HERE / "AndroidManifest.xml", "-I", android, "-o", plain)
    with zipfile.ZipFile(plain, "a", zipfile.ZIP_DEFLATED) as apk:
        apk.write(classes, "classes.dex")
        # The system maps the library right out of the file, which needs it uncompressed.
        apk.write(library, f"lib/arm64-v8a/{library.name}", zipfile.ZIP_STORED)
    run(tools / f"zipalign{program}", "-f", "-P", "16", "4", plain, aligned)
    java_tool(
        tools / "lib" / "apksigner.jar",
        "com.android.apksigner.ApkSignerTool",
        "sign",
        "--ks",
        debug_key(),
        "--ks-pass",
        "pass:android",
        "--out",
        APK,
        aligned,
    )


def main():
    install = sys.argv[1:] == ["--install"]
    if sys.argv[1:] and not install:
        sys.exit(__doc__)
    sdk = sdk_folder()
    tools = newest(sdk / "build-tools", "build-tools")
    android = newest(sdk / "platforms", "platforms") / "android.jar"
    OUT.mkdir(parents=True, exist_ok=True)
    library = build_library(sdk)
    pack(tools, android, library, build_classes(tools, android))
    print(APK)
    if install:
        run(sdk / "platform-tools" / ("adb.exe" if WINDOWS else "adb"), "install", "-r", APK)


main()
