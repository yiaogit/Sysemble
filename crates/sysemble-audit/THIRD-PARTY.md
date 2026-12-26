# What comes from others

The programs in this crate, and every sentence they print, were written for
it. No code, no table and no wording of another tool is in it. Two things do
come from others: which requirements there are, and which values they ask for.

## SCAP Security Guide 0.1.83

From ComplianceAsCode/content, tag `v0.1.83` (commit
`35eedbe1c53e13a7bf5359ebcc6fde74487ebf83`), were taken the names of its rules,
as the field `upstream` of a row, and what these rules ask for:

| Here | What was taken |
| --- | --- |
| `src/rules/ssh.rs` | which settings of `sshd_config` count, and their values |
| `src/rules/kernel_build.rs` | which options a kernel is built with, and their values |
| `src/rules/runtime.rs` | which `sysctl` keys count, and their values |
| `src/rules/drivers.rs` | which drivers are kept out |
| `src/rules/mounted.rs` | which options go with which mount |
| `src/rules/sensitive.rs` | which files are not everybody's |
| `src/rules/mod.rs` (`upstream`) | which published rules the others stand for |

Where a row says something else than the published rule, for another release of
a kernel, another processor or another kind of system, that is said beside it.
`cargo run -p sysemble-audit --example look -- --requirements` lists all of
them with these names, and `tools/audit/upstream.py` holds the list against a
release.

Its licence:

```text
SPDX license identifier: BSD-3-Clause
Copyright (c) 2012-2017, Red Hat, Inc.
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions are met:
    * Redistributions of source code must retain the above copyright
      notice, this list of conditions and the following disclaimer.
    * Redistributions in binary form must reproduce the above copyright
      notice, this list of conditions and the following disclaimer in the
      documentation and/or other materials provided with the distribution.
    * Neither the name of the Red Hat nor the
      names of its contributors may be used to endorse or promote products
      derived from this software without specific prior written permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS" AND
ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE LIABLE FOR ANY
DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
(INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
(INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## Published requirements

Only their numbers are named, never their text: NIST SP 800-53, CIS Controls
v8, Annex I of Regulation (EU) 2024/2847, ETSI EN 304 626 (a draft), ANSSI
BP-028. Which options a kernel is better built with is also what the Kernel
Self-Protection Project recommends; its list was read, and nothing copied.
