#!/usr/bin/env python3
"""Slim a linux-lts module tree down to amdgpu + its dependency closure and
write modules.dep for busybox modprobe. Usage:
    gen-modules-dep.py <modroot> <kver>
modroot = path containing lib/modules/<kver>/ (inside the initramfs root).
"""
import os, re, sys

modroot, kver = sys.argv[1], sys.argv[2]
base = os.path.join(modroot, "lib", "modules", kver)

# collect every .ko(.xz/.gz) path and its dependencies from modinfo strings
kos = {}
alias_re = re.compile(rb"alias=\S+")
dep_re = re.compile(rb"depends=([^;\x00]*)")
name_re = re.compile(rb"name=(\S+)")
firm_sig = re.compile(rb"firmware=(\S+)")

def base_name(p):
    stem = os.path.basename(p)
    for ext in (".ko.xz", ".ko.gz", ".ko.zst", ".ko"):
        if stem.endswith(ext):
            return stem[: -len(ext)]
    return stem

for dirpath, _dirs, files in os.walk(os.path.join(base, "kernel")):
    for f in files:
        if not f.endswith((".ko", ".ko.xz", ".ko.gz", ".ko.zst")):
            continue
        path = os.path.join(dirpath, f)
        raw = open(path, "rb").read()
        if f.endswith(".xz") or f.endswith(".zst"):
            # compressed module: scan the tail where modinfo strings still
            # appear unaligned — unreliable; instead use filename + lzma via
            # xz if present. Fall back to reading the xz payload raw.
            try:
                import lzma
                raw = lzma.decompress(raw)
            except Exception:
                pass
        deps = set()
        for m in dep_re.finditer(raw):
            for d in m.group(1).decode(errors="ignore").split(","):
                d = d.strip()
                if d:
                    deps.add(d)
        # file may not match its modinfo name exactly; trust filename
        kos[base_name(path)] = path, deps

# dependency closure starting from amdgpu
def closure(start):
    seen, stack = set(), [start]
    while stack:
        cur = stack.pop()
        if cur in seen:
            continue
        seen.add(cur)
        info = kos.get(cur)
        if info:
            for dep in info[1]:
                stack.append(dep)
    return seen

want = closure("amdgpu")
missing = {d for d in want if d not in kos and d != "amdgpu"}
# also keep the root drm.ko and any module referenced by path wildcards
extra_keep = {"drm"}
want |= extra_keep

# rewrite the tree: keep only wanted modules
removed = 0
for name, (path, _deps) in kos.items():
    if name not in want:
        os.remove(path)
        removed += 1
        # prune empty dirs
        d = os.path.dirname(path)
        while d.endswith("kernel") is False and os.path.isdir(d) and not os.listdir(d):
            os.rmdir(d)
            d = os.path.dirname(d)

# modules.dep: relative paths sorted, deps as module names with .ko suffix
lines = []
for name in sorted(kos):
    if name not in want:
        continue
    path, deps = kos[name]
    if not os.path.exists(path):
        continue
    rel = os.path.relpath(path, base)
    depnames = " ".join(d + ".ko" for d in sorted(deps) if d in kos and d in want)
    lines.append(f"{rel}: {depnames}".rstrip())
os.makedirs(os.path.join(base, "modules.builtin"), exist_ok=True) if not os.path.exists(os.path.join(base, "modules.builtin")) else None
with open(os.path.join(base, "modules.dep"), "w") as fh:
    fh.write("\n".join(lines) + "\n")
with open(os.path.join(base, "modules.alias"), "w") as fh:
    fh.write("# Aliases extracted from modinfo, pci ones only\n")
    for name in sorted(kos):
        if name not in want:
            continue
        raw = open(kos[name][0], "rb").read()
        for m in re.finditer(rb"alias=(pci:\S+)", raw):
            fh.write(f"alias {m.group(1).decode()} {name}\n")
    fh.write("alias amdgpu amdgpu\n")
kept = [n for n in kos if n in want and os.path.exists(kos[n][0])]
print(f"kept {len(kept)} modules, removed {removed}; missing deps: {sorted(missing) if missing else 'none'}")
print("\n".join(sorted(kept)[:12]))
