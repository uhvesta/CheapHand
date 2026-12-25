# Third-party notices

CheapHand is under the MIT License (see [LICENSE](LICENSE)). It also holds or comes with the work of others.

## FreeHand

The system prompt in `crates/core/profiles/full.md` is adapted from [FreeHand](https://github.com/microsoft/freehand)'s, and so is the idea of a context file that the model edits.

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

## Rust crates

A built program contains the crates that `Cargo.lock` names, under the MIT License, the Apache License 2.0 and others that ask for no more than to be named. `tools/licenses.py` writes the text of each, and a release made with `tools/release.sh` carries them in `LICENSES-OF-CRATES.txt`. Among them is GitHub's Copilot SDK for Rust, under the MIT License.

## GitHub Copilot runtime

The Copilot runtime is not part of CheapHand, and CheapHand's license doesn't cover it. `cheaphand setup` downloads it from npm, where it comes with a license of its own.
