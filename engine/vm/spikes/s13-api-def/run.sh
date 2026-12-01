#!/usr/bin/env bash
# Regenerate every output quoted in docs/experiments/2026-12-01-s13-api-definition.md.
# Toolchain: repo-local Rust at ../../.tools (see README.md), or any cargo on PATH.
set -uo pipefail
cd "$(dirname "$0")"
mkdir -p out

cargo build --bins || exit 1
A=./target/debug/s13-a
B=./target/debug/s13-b

# a. help
$A env up --help   > out/a-help-env-up.txt
$A env exec --help > out/a-help-env-exec.txt
$A job wait --help > out/a-help-job-wait.txt
$B env up --help   > out/b-help-env-up.txt
$B env exec --help > out/b-help-env-exec.txt
$B job wait --help > out/b-help-job-wait.txt

# b. args -> request JSON
$A env up dev > out/a-request-env-up.json
$A env exec --env dev --env-vars FOO=bar -- make test > out/a-request-env-exec.json
$A job wait job-1 > out/a-request-job-wait.json
$B env up dev > out/b-request-env-up.json
$B env exec --env dev --env-vars FOO=bar -- make test > out/b-request-env-exec.json
$B job wait job-1 > out/b-request-job-wait.json

# c. validate requests
for f in samples/*.json; do
  n=$(basename "$f" .json)
  { $A validate "$f"; echo "exit=$?"; } > "out/a-validate-$n.txt" 2>&1
  { $B validate "$f"; echo "exit=$?"; } > "out/b-validate-$n.txt" 2>&1
done
echo '{"name":"dev","state":"running","ip":"192.0.2.10","ssh_command":"ssh dev@192.0.2.10"}' > out/result-env-up.json
$A check-result env.up out/result-env-up.json > out/a-check-result.txt 2>&1
$B check-result env.up out/result-env-up.json > out/b-check-result.txt 2>&1

# d. Markdown guides
$A guide > out/guide-a.md
$B guide > out/guide-b.md

# e. contract manifests
$A contract > out/contract-a.json
$B contract > out/contract-b.json

# 做法乙导出的接口定义，以及 做法甲 直接消费它（互操作）
$B export > out/b-api.json
S13_API=out/b-api.json $A env up --help > out/a-help-from-b-export.txt
S13_API=out/b-api.json $A env up --name dev > out/a-request-from-b-export.json
for f in samples/bad-range.json samples/valid-env-up.json; do
  n=$(basename "$f" .json)
  { S13_API=out/b-api.json $A validate "$f"; echo "exit=$?"; } > "out/a-with-b-api-$n.txt" 2>&1
done

# 第四个方法：做法甲只加 JSON
python3 - <<'PY'
import json
d = json.load(open('api/v1.json'))
d['methods']['env.down'] = {
    "summary": "停止并删除一个工位。",
    "description": "第四个方法的实验：只加数据，不改 Rust。",
    "long_running": False,
    "streaming": False,
    "errors": ["SYSEMBLE_INVALID_ARGUMENT", "SYSEMBLE_NOT_FOUND"],
    "params": {
        "type": "object", "additionalProperties": False, "required": ["name"],
        "properties": {
            "name": {"type": "string", "pattern": "^[a-z][a-z0-9-]{0,31}$",
                     "description": "工位名"}
        },
    },
    "result": {
        "type": "object", "additionalProperties": False, "required": ["name", "state"],
        "properties": {
            "name": {"type": "string"},
            "state": {"type": "string", "enum": ["stopped"], "description": "固定为 stopped"},
        },
    },
    "x-cli": {"positional": ["name"]},
    "x-contract": {"minimal": {"name": "dev"}, "invalid": {"name": "Dev"},
                   "invalid_note": "name 违反模式"},
}
json.dump(d, open('out/v1-plus.json', 'w'), ensure_ascii=False, indent=2)
PY
S13_API=out/v1-plus.json $A env down --help > out/a-plus-help-env-down.txt
S13_API=out/v1-plus.json $A contract > out/a-plus-contract.json

# 做法甲的两种失败模式：schema 关键字拼错、缺 x-contract
python3 - <<'PY'
import json
d = json.load(open('api/v1.json'))
p = d['methods']['env.up']['params']['properties']['cpus']
p.pop('minimum', None)
p['minimun'] = 1
json.dump(d, open('out/v1-typo-keyword.json', 'w'), ensure_ascii=False, indent=2)

d2 = json.load(open('api/v1.json'))
d2['methods']['env.up'].pop('x-contract', None)
json.dump(d2, open('out/v1-missing-contract.json', 'w'), ensure_ascii=False, indent=2)
PY
cat > out/cpus0.json <<'EOF'
{"v":1,"id":"c1","method":"env.up","params":{"name":"dev","cpus":0},"client":{"cli":"0.1.0","session":"default","agent":"s13","cwd":"/tmp"}}
EOF
{ S13_API=out/v1-typo-keyword.json $A validate out/cpus0.json; echo "exit=$?"; } > out/a-typo-keyword-validate.txt 2>&1
{ S13_API=out/v1-missing-contract.json $A guide >/dev/null; echo "exit=$?"; } > out/a-missing-contract.txt 2>&1

echo "done. outputs in $PWD/out"
