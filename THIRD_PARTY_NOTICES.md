# Umark Third-Party Notices

This file records third-party software introduced directly by Umark product
crates. Cargo's locked dependency graph remains authoritative for all
transitive packages and versions. Step 4B adds exactly two direct external
dependencies to `umark-document`: `ropey` 1.6.1 and `thiserror` 2.0.20.
`thiserror-impl` 2.0.20 is the proc-macro implementation selected by the
locked `thiserror` dependency.

Step 4C adds `quickcheck` 1.1.0 only as a development dependency of
`umark-document`, with default features disabled. It is used by tests and is
not shipped in Umark product binaries or linked through the FFI release path.

Step 4D adds `sha2` 0.10.9 as a production dependency of `umark-document` for
SHA-256 file revisions and Recovery integrity checks. Optional assembly is not
enabled.

The separately resolved `ropey` 2.0.0-beta.1 package is an existing upstream
GPUI dependency. Step 4B does not select it for Umark's document model and
does not change its version or source.

## Ropey 1.6.1

- Package: `ropey`
- Version: `1.6.1`
- Source: `https://crates.io/crates/ropey/1.6.1`
- Repository: `https://github.com/cessen/ropey`
- Author: Nathan Vegdahl
- License expression: `MIT`
- Cargo checksum: `93411e420bcd1a75ddd1dc3caf18c23155eda2c090631a85af21ba19e97093b5`

The complete license notice distributed with Ropey 1.6.1 follows:

```text
Copyright (c) 2017 Nathan Vegdahl

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies
of the Software, and to permit persons to whom the Software is furnished to do
so, subject to the following conditions:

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

## thiserror 2.0.20

- Package: `thiserror`
- Version: `2.0.20`
- Source: `https://crates.io/crates/thiserror/2.0.20`
- Repository: `https://github.com/dtolnay/thiserror`
- Author: David Tolnay
- SPDX license expression: `MIT OR Apache-2.0`
- Upstream license files: `LICENSE-MIT`, `LICENSE-APACHE`
- Cargo checksum: `ec86235f5fcc2a73650310756d2ac5b138a5780bbbdfae3eeccec992c435ba4f`

## thiserror-impl 2.0.20

- Package: `thiserror-impl`
- Version: `2.0.20`
- Role: proc-macro implementation detail of `thiserror`
- Source: `https://crates.io/crates/thiserror-impl/2.0.20`
- Repository: `https://github.com/dtolnay/thiserror`
- Author: David Tolnay
- SPDX license expression: `MIT OR Apache-2.0`
- Upstream license files: `LICENSE-MIT`, `LICENSE-APACHE`
- Cargo checksum: `bc04cd3e1236dd4a98afca4569f2deb3f120e5422a4023be2cb683f8486292af`

Umark distributes `thiserror` and `thiserror-impl` under the MIT option of
their `MIT OR Apache-2.0` license expression. Their complete `LICENSE-MIT`
text follows:

```text
Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
```

## SHA-2 0.10.9

- Package: `sha2`
- Version: `0.10.9`
- Role: SHA-256 file revisions and Recovery integrity checks
- Source: `https://crates.io/crates/sha2/0.10.9`
- Repository: `https://github.com/RustCrypto/hashes`
- Authors: RustCrypto Developers
- SPDX license expression: `MIT OR Apache-2.0`
- Selected license: `MIT`
- Optional assembly feature: disabled
- Cargo checksum: `a7507d819769d01a365ab707794a4084392c824f54a7a6a7862f8c3d0892b283`

Umark distributes SHA-2 0.10.9 under the MIT option of its
`MIT OR Apache-2.0` license expression. Its complete `LICENSE-MIT` text follows:

```text
Copyright (c) 2006-2009 Graydon Hoare
Copyright (c) 2009-2013 Mozilla Foundation
Copyright (c) 2016 Artyom Pavlov

Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
```

## QuickCheck 1.1.0 (test-only)

- Package: `quickcheck`
- Version: `1.1.0`
- Role: property-testing development dependency; not shipped
- Default features: disabled
- Source: `https://crates.io/crates/quickcheck/1.1.0`
- Repository: `https://github.com/BurntSushi/quickcheck`
- Author: Andrew Gallant
- SPDX license expression: `Unlicense OR MIT`
- Selected license: `MIT`
- Upstream license file: `LICENSE-MIT`
- Cargo checksum: `95c589f335db0f6aaa168a7cd27b1fc6920f5e1470c804f814d9cd6e62a0f70b`

Umark uses QuickCheck 1.1.0 under the MIT option of its
`Unlicense OR MIT` license expression. Its complete `LICENSE-MIT` text follows:

```text
The MIT License (MIT)

Copyright (c) 2015 Andrew Gallant

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```
