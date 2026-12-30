# Building pometerm

On Debian 13 (amd64), with Rust 1.85 or later from rustup.

For this machine (text mode, and the tests):

```sh
sudo apt install build-essential libdrm-dev libfreetype-dev libjpeg62-turbo-dev libpng-dev
cargo build --release
cargo test
python3 tests/session.py
python3 tests/keys.py 10000
```

For the Pomera (armhf), as a package:

```sh
sudo dpkg --add-architecture armhf && sudo apt update
sudo apt install gcc-arm-linux-gnueabihf libdrm-dev:armhf libfreetype-dev:armhf libjpeg62-turbo-dev:armhf libpng-dev:armhf
rustup target add armv7-unknown-linux-gnueabihf
tools/make_deb.sh
```

The headers and libraries can also come from a directory of unpacked packages: set `POMETERM_SYSROOT` to it.

`tests/pomera/run.sh` tests on the device itself. It takes over the console, types with a virtual keyboard and needs root.

`term/` is the terminal without any system call, `pometerm/` the program, `pometerm/c/` the thin C parts.
