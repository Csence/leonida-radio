# Third-party notices

## bcpack-rs

`runtime/extract/src/logos/bcpack.rs` and `runtime/extract/src/logos/bcpack_tables.rs` are adapted from [bcpack-rs](https://github.com/Ahmet-Dedeler/bcpack-rs) (commit c23cf5c) by Ahmet Dedeler, by way of the project's earlier Python port (`bcpack.py`, in the git history):
- the rANS lane decoder and its tables come from its `python/` folder
- the BC7 block rebuild is ported from its `src/bc7.rs`
- the BC7 tables are generated from its `data/bc7.json`

bcpack-rs is licensed MIT OR Apache-2.0; it is used here under the MIT license:

```
MIT License

Copyright (c) 2026 Ahmet Dedeler

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Microsoft silicon-rans

`runtime/extract/src/logos/bcpack_tables.rs` contains the rANS model tables of `mdu_minirans.v` from [silicon-rans](https://github.com/microsoft/silicon-rans) (commit 2f6827d). The lane decoder in `runtime/extract/src/logos/bcpack.rs` is a port of that file's `decoder` module. Both are used under this license:

```
MIT License

Copyright (c) Microsoft Corporation.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Rust crates in radio_extract.exe

The extraction (`runtime/extract`) is built with these crates from [crates.io](https://crates.io), and they are compiled into `radio_extract.exe`, which is inside `RadioPlayer.exe`. Where a crate offers a choice of licenses, it is used here under the MIT license. The runtime layer (`radio_runtime.dll`) uses none of them.

| Crate | Version | Used under | Copyright |
|---|---|---|---|
| [adler2](https://github.com/oyvindln/adler2) | 2.0.1 | MIT | Jonas Schievink, oyvindln |
| [cfg-if](https://github.com/rust-lang/cfg-if) | 1.0.5 | MIT | Copyright (c) 2014 Alex Crichton |
| [crc32fast](https://github.com/srijs/rust-crc32fast) | 1.5.6 | MIT | Copyright (c) 2018 Sam Rijs, Alex Crichton and contributors |
| [equivalent](https://github.com/indexmap-rs/equivalent) | 1.0.3 | MIT | Copyright (c) 2016--2023, the equivalent authors |
| [flate2](https://github.com/rust-lang/flate2-rs) | 1.1.11 | MIT | Copyright (c) 2014-2026 Alex Crichton |
| [foldhash](https://github.com/orlp/foldhash) | 0.2.0 | Zlib | Copyright (c) 2024 Orson Peters |
| [hashbrown](https://github.com/rust-lang/hashbrown) | 0.17.2 | MIT | Copyright (c) 2016 Amanieu d'Antras |
| [indexmap](https://github.com/indexmap-rs/indexmap) | 2.14.2 | MIT | Copyright (c) 2016--2017, the indexmap authors |
| [itoa](https://github.com/dtolnay/itoa) | 1.0.19 | MIT | David Tolnay |
| [memchr](https://github.com/BurntSushi/memchr) | 2.8.4 | MIT | Copyright (c) 2015 Andrew Gallant |
| [miniz_oxide](https://github.com/Frommi/miniz_oxide) | 0.9.1 | MIT | Copyright 2013-2014 RAD Game Tools and Valve Software; Copyright 2010-2014 Rich Geldreich and Tenacious Software LLC; Frommi, oyvindln |
| [serde](https://github.com/serde-rs/serde), serde_core | 1.0.229 | MIT | Erick Tryzelaar, David Tolnay |
| [serde_json](https://github.com/serde-rs/json) | 1.0.156 | MIT | the serde_json authors (Erick Tryzelaar, David Tolnay) |
| [simd-adler32](https://github.com/mcountryman/simd-adler32) | 0.3.10 | MIT | Copyright (c) 2021 Marvin Countryman |
| [zmij](https://github.com/dtolnay/zmij) | 1.0.23 | MIT | David Tolnay |

`serde_derive`, `syn`, `quote`, `proc-macro2` and `unicode-ident` are used only while compiling and aren't part of the exe.

The MIT license, with each crate's copyright as listed above:

```
Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

foldhash's license (Zlib):

```
Copyright (c) 2024 Orson Peters

This software is provided 'as-is', without any express or implied warranty. In
no event will the authors be held liable for any damages arising from the use of
this software.

Permission is granted to anyone to use this software for any purpose, including
commercial applications, and to alter it and redistribute it freely, subject to
the following restrictions:

1. The origin of this software must not be misrepresented; you must not claim
    that you wrote the original software. If you use this software in a product,
    an acknowledgment in the product documentation would be appreciated but is
    not required.

2. Altered source versions must be plainly marked as such, and must not be
    misrepresented as being the original software.

3. This notice may not be removed or altered from any source distribution.
```
