#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
# Copyright (C) 2026 Tsiry Sandratraina
"""Build the F25 syscall headers from the syscall FIDL with the matching host tools."""
import concurrent.futures
import os
from pathlib import Path
import platform
import subprocess
import sys
import tempfile


def run(*args, **kwargs):
    subprocess.run(args, check=True, **kwargs)


def generate(src, gen):
    # All tool objects, the Go cache and FIDL IR are disposable.
    with tempfile.TemporaryDirectory(dir=gen.parent) as tmp:
        out = Path(tmp)
        fidl = src / "tools/fidl/fidlc"
        re2 = out / "re2"
        re2.mkdir()
        rev = subprocess.check_output(
            ["git", "-C", src, "rev-parse", "HEAD:third_party/re2/src"], text=True
        ).strip()
        run("curl", "-fsSL", "--retry", "3", "-o", out / "re2.tgz",
            f"https://codeload.github.com/google/re2/tar.gz/{rev}")
        run("tar", "-xzf", out / "re2.tgz", "-C", re2, "--strip-components=1")
        run("cmake", "-G", "Ninja", "-S", re2, "-B", out / "re2-build",
            "-DRE2_BUILD_TESTING=OFF", "-DCMAKE_BUILD_TYPE=MinSizeRel")
        run("cmake", "--build", out / "re2-build", "-j4")
        flags = ["-std=c++20", "-Os", "-DNDEBUG", "-Wno-deprecated-declarations"]
        includes = [src, re2, src / "sdk/lib/fit/include", src / "sdk/lib/stdcompat/include",
                    src / "zircon/system/public", src / "zircon/system/ulib/zircon-internal/include"]
        libs = [out / "re2-build/libre2.a"]
        if platform.system() == "Darwin":
            ssl = Path(subprocess.check_output(["brew", "--prefix", "openssl@3"], text=True).strip())
            includes.append(ssl / "include")
            libs.append(ssl / "lib/libcrypto.dylib")
        else:
            libs.append("-lcrypto")
        flags.extend("-I" + str(d) for d in includes)
        schema = out / "schema.cc"
        run("sh", fidl / "gen-json-schema.sh", schema, fidl / "schema.json")
        unused = {"linter", "linting_tree_callbacks", "span_sequence_tree_visitor", "formatter",
                  "findings_json", "template_string"}
        sources = [p for p in sorted((fidl / "src").glob("*.cc")) if p.stem not in unused]
        sources += [schema, fidl / "cmd/fidlc/main.cc", src / "src/lib/fxl/third_party/icu/icu_utf.cc",
                    src / "zircon/system/ulib/zx-panic-libc/zx_panic_libc.cc"]
        sources += [src / "src/lib/fxl/strings" / name for name in ("trim.cc", "utf_codecs.cc", "split_string.cc")]
        compiler = os.environ.get("HOST_CXX", "clang++")

        def compile_one(source):
            obj = out / (source.stem + ".o")
            run(compiler, *flags, "-c", source, "-o", obj)
            return obj

        with concurrent.futures.ThreadPoolExecutor(4) as pool:
            objects = list(pool.map(compile_one, sources))
        run(compiler, *objects, *libs, "-o", out / "fidlc")
        gopath = out / "src/go.fuchsia.dev"
        gopath.mkdir(parents=True)
        (gopath / "fuchsia").symlink_to(src, target_is_directory=True)
        run("go", "build", "-o", out / "zither", "go.fuchsia.dev/fuchsia/zircon/tools/zither/cmd",
            env={**os.environ, "GOPATH": str(out), "GO111MODULE": "off", "GOCACHE": str(out / "gocache")})
        inputs = sorted(Path("zircon/vdso").joinpath(p.name) for p in (src / "zircon/vdso").glob("*.fidl"))
        run(out / "fidlc", "--available", "fuchsia:HEAD", "--experimental", "zx_c_types",
            "--json", out / "zx.json", "--files", *inputs, cwd=src)
        dest = out / "headers"
        for backend in ("kernel", "legacy_syscall_cdecl"):
            run(out / "zither", "-ir", out / "zx.json", "-backend", backend,
                "-output-dir", dest, cwd=src)
        dest.rename(gen)


if __name__ == "__main__":
    generate(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
