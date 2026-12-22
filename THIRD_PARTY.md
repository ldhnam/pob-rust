# Third-party material

The code in this repository is under the MIT license in [LICENSE](LICENSE). Parts of it are
translated from, or derived from, the work below, whose notices must be kept.

The MIT license does **not** cover Path of Exile's game data and art (see the next section).

## Path of Exile game data and art

The game data in `data/`, the game text in the test fixtures and generated code, and the passive
tree art in `assets/tree/` belong to Grinding Gear Games. They are included for this
non-commercial fan tool only, with no claim of ownership, and nothing here gives you a license to
them.

This product isn't affiliated with or endorsed by Grinding Gear Games in any way.

## Path of Building Community

<https://github.com/PathOfBuildingCommunity/PathOfBuilding>

The calculation engine, the mod parser (partly converted by a code generator), the GUI's layout and
the exported data come from Path of Building.

```text
Copyright (c) 2016 David Gowor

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

## LuaJIT and Lua

<https://luajit.org> and <https://www.lua.org>

`crates/pob-lua-pattern` is a port of the pattern matching in LuaJIT's `lib_string.c`, which
includes code from Lua. Both have the same license text:

```text
LuaJIT -- a Just-In-Time Compiler for Lua. http://luajit.org/
Copyright (C) 2005-2015 Mike Pall. All rights reserved.

Lua
Copyright (C) 1994-2012 Lua.org, PUC-Rio.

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
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.  IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

## DejaVu fonts

The fonts in `assets/fonts/` are under their own license:
[assets/fonts/DejaVu-LICENSE.txt](assets/fonts/DejaVu-LICENSE.txt).

The app also contains the fonts that come with egui: Ubuntu Light (Ubuntu font licence), Noto Emoji
(SIL Open Font License), Hack and an emoji icon font (MIT).

## Rust dependencies

The crates this project depends on aren't in the repository; each has its own license.
