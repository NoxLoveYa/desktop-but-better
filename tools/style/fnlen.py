# fnlen.py [LIMIT] [PATH...]: functions longer than LIMIT lines in crates/ and tools/, longest first.
import os, re, sys

LIMIT = int(sys.argv[1]) if len(sys.argv) > 1 else 80
FN = re.compile(r'^\s*(?:pub(?:\([^)]*\))?\s+)?(?:(?:const|async|unsafe|extern\s+"\w+")\s+)*fn\s+(\w+)')
TOKEN = re.compile(r'//[^\n]*|/\*.*?\*/|b?r(#*)".*?"\1|b?"(?:\\.|[^"\\])*"|\'(?:\\.|[^\\\'\n])\'|[{}\n]', re.S)
found = []
for base in ("crates", "tools"):
    for folder, _, files in os.walk(base):
        if "target" in folder.split(os.sep):
            continue
        for name in files:
            if not name.endswith(".rs"):
                continue
            path = os.path.join(folder, name)
            text = open(path, encoding="utf-8").read()
            depth, starts = 0, [0]
            for m in TOKEN.finditer(text):
                t = m.group(0)
                if t == "{":
                    depth += 1
                elif t == "}":
                    depth -= 1
                else:
                    starts.extend([depth] * t.count("\n"))
            lines = text.split("\n")
            test_from = next((i for i, l in enumerate(lines) if re.match(r"\s*(pub(\(crate\))? )?mod tests\b", l)), len(lines))
            is_test = name == "tests.rs" or os.sep + "tests" + os.sep in path
            for i, line in enumerate(lines):
                m = FN.match(line)
                if not m:
                    continue
                d, opened = starts[i], False
                for k in range(i + 1, len(starts)):
                    opened = opened or starts[k] > d
                    if opened and starts[k] <= d:
                        if k - i > LIMIT:
                            kind = "test" if is_test or i > test_from else "code"
                            found.append((k - i, kind, f"{path}:{i + 1}", m.group(1)))
                        break
                    if not opened and lines[k - 1].rstrip().endswith(";"):
                        break
for n, kind, where, fn in sorted(found, reverse=True):
    print(f"{n:4} {kind} {where} {fn}")
print(f"{len(found)} functions over {LIMIT} lines")
