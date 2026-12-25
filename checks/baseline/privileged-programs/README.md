# No privileged program beyond the declared list

**Proves.** On every mounted file system that has storage behind it (tmpfs
included) there is no setuid file, setgid file or file with capabilities that
the parameters do not declare. Capabilities must be the declared ones exactly.

**Does not prove.** That the declared programs are harmless or unmodified, or
that nobody gains rights another way (sudo rules, services, group membership,
writable files that root runs). File systems that are not mounted, and files
hidden under a mount point, are not looked into.

| Parameter | Default | Meaning |
| --- | --- | --- |
| `ALLOW` | a list for a small Debian server | `setuid <path>`, `setgid <path>` or `capability <path> <capabilities>` as `getcap` prints them. Repeatable. A program that is listed and missing is no failure. |
| `EXPECT_SOME` | `yes` | Finding nothing at all is a failure, because the search has more likely not worked. `no` for a machine without any such program. |

Shorten the default list to what your machine needs. To see what it has, run
the check with your parameters: undeclared programs are printed in the form
the list wants.

**The defect** (`undeclared-setuid-program`) installs a setuid root copy of
`true`, which gives nobody anything. It does not exercise the setgid and
capability halves.

**Needs** GNU `find` and `getcap` (package `libcap2-bin`) in the machine.
