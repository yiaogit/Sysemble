# S8b BIOS/UEFI menu OCR

Condition names as in first-round table. Each condition: one discarded warm-up + 5 timed runs; `cold` is the warm-up.

## menu-bios
| condition | title lines complete | phrases | false positives | CER collapsed | median ms | cold ms | stable |
|---|---|---|---|---|---|---|---|
| accurate-s1-orig-lang0 | 5/5 | 10/10 | 0 | 0.106 | 180 | 223 | True |
| accurate-s1-orig-lang1 | 4/5 | 10/10 | 0 | 0.115 | 237 | 250 | True |
| accurate-s1-invert-lang0 | 5/5 | 10/10 | 0 | 0.124 | 183 | 183 | True |
| accurate-s1-invert-lang1 | 5/5 | 10/10 | 0 | 0.124 | 238 | 241 | True |
| accurate-s2n-orig-lang0 | 4/5 | 10/10 | 0 | 0.097 | 218 | 227 | True |
| accurate-s2n-orig-lang1 | 4/5 | 10/10 | 0 | 0.097 | 276 | 272 | True |
| accurate-s2n-invert-lang0 | 4/5 | 10/10 | 0 | 0.142 | 222 | 220 | True |
| accurate-s2n-invert-lang1 | 4/5 | 10/10 | 0 | 0.142 | 278 | 278 | True |
| accurate-s2s-orig-lang0 | 4/5 | 10/10 | 0 | 0.097 | 220 | 221 | True |
| accurate-s2s-orig-lang1 | 4/5 | 10/10 | 0 | 0.097 | 276 | 278 | True |
| accurate-s2s-invert-lang0 | 5/5 | 10/10 | 0 | 0.133 | 224 | 224 | True |
| accurate-s2s-invert-lang1 | 5/5 | 10/10 | 0 | 0.133 | 281 | 279 | True |
| fast-s1-orig-lang0 | 2/5 | 7/10 | 0 | 0.248 | 102 | 105 | True |
| fast-s1-orig-lang1 | 2/5 | 7/10 | 0 | 0.248 | 148 | 143 | True |
| fast-s1-invert-lang0 | 2/5 | 7/10 | 0 | 0.248 | 104 | 104 | True |
| fast-s1-invert-lang1 | 2/5 | 7/10 | 0 | 0.248 | 145 | 145 | True |
| fast-s2n-orig-lang0 | 1/5 | 4/10 | 0 | 0.283 | 108 | 109 | True |
| fast-s2n-orig-lang1 | 1/5 | 4/10 | 0 | 0.292 | 149 | 149 | True |
| fast-s2n-invert-lang0 | 1/5 | 4/10 | 0 | 0.283 | 108 | 109 | True |
| fast-s2n-invert-lang1 | 1/5 | 4/10 | 0 | 0.292 | 150 | 150 | True |
| fast-s2s-orig-lang0 | 1/5 | 4/10 | 0 | 0.283 | 111 | 112 | True |
| fast-s2s-orig-lang1 | 1/5 | 4/10 | 0 | 0.292 | 154 | 152 | True |
| fast-s2s-invert-lang0 | 1/5 | 4/10 | 0 | 0.283 | 112 | 114 | True |
| fast-s2s-invert-lang1 | 1/5 | 4/10 | 0 | 0.292 | 154 | 153 | True |

## menu-uefi
| condition | title lines complete | phrases | false positives | CER collapsed | median ms | cold ms | stable |
|---|---|---|---|---|---|---|---|
| accurate-s1-orig-lang0 | 2/3 | 10/10 | 0 | 2.847 | 203 | 229 | True |
| accurate-s1-orig-lang1 | 2/3 | 10/10 | 0 | 2.847 | 273 | 274 | True |
| accurate-s1-invert-lang0 | 2/3 | 10/10 | 0 | 2.917 | 207 | 205 | True |
| accurate-s1-invert-lang1 | 2/3 | 10/10 | 0 | 2.931 | 276 | 281 | True |
| accurate-s2n-orig-lang0 | 3/3 | 10/10 | 0 | 2.792 | 234 | 235 | True |
| accurate-s2n-orig-lang1 | 3/3 | 10/10 | 0 | 2.792 | 313 | 312 | True |
| accurate-s2n-invert-lang0 | 3/3 | 10/10 | 0 | 2.875 | 241 | 240 | True |
| accurate-s2n-invert-lang1 | 3/3 | 10/10 | 0 | 2.889 | 312 | 314 | True |
| accurate-s2s-orig-lang0 | 3/3 | 10/10 | 0 | 2.847 | 241 | 242 | True |
| accurate-s2s-orig-lang1 | 3/3 | 10/10 | 0 | 2.847 | 315 | 316 | True |
| accurate-s2s-invert-lang0 | 3/3 | 10/10 | 0 | 2.889 | 241 | 247 | True |
| accurate-s2s-invert-lang1 | 3/3 | 10/10 | 0 | 2.889 | 319 | 323 | True |
| fast-s1-orig-lang0 | 1/3 | 8/10 | 0 | 2.903 | 109 | 108 | True |
| fast-s1-orig-lang1 | 1/3 | 8/10 | 0 | 2.903 | 152 | 152 | True |
| fast-s1-invert-lang0 | 1/3 | 8/10 | 0 | 2.903 | 108 | 108 | True |
| fast-s1-invert-lang1 | 1/3 | 8/10 | 0 | 2.903 | 153 | 157 | True |
| fast-s2n-orig-lang0 | 1/3 | 8/10 | 0 | 2.903 | 115 | 114 | True |
| fast-s2n-orig-lang1 | 1/3 | 8/10 | 0 | 2.903 | 160 | 159 | True |
| fast-s2n-invert-lang0 | 1/3 | 8/10 | 0 | 2.903 | 116 | 116 | True |
| fast-s2n-invert-lang1 | 1/3 | 8/10 | 0 | 2.903 | 161 | 161 | True |
| fast-s2s-orig-lang0 | 1/3 | 8/10 | 0 | 2.903 | 120 | 120 | True |
| fast-s2s-orig-lang1 | 1/3 | 8/10 | 0 | 2.903 | 165 | 164 | True |
| fast-s2s-invert-lang0 | 1/3 | 8/10 | 0 | 2.903 | 120 | 121 | True |
| fast-s2s-invert-lang1 | 1/3 | 8/10 | 0 | 2.903 | 166 | 165 | True |

