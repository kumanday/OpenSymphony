### Prerequisites

#### Rust 1.97.1 or newer

**macOS / Linux**
1. Visit [rustup.rs](https://rustup.rs/).
2. Copy the install command shown on that page.
3. Run it in Terminal and follow the prompts.
4. Run `rustup update stable`.
5. Open a new terminal window after installation.
6. Verify the installation with `rustc +stable --version`.

**Windows**
1. Visit [rustup.rs](https://rustup.rs/).
2. Download the Windows installer shown there.
3. Run it and follow the prompts.
4. Run `rustup update stable`.
5. Open a new PowerShell or Command Prompt window after installation.
6. Verify the installation with `rustc +stable --version`.

OpenSymphony 2.11.0 and newer require Rust 1.97.1. The repository pins that
toolchain in `rust-toolchain.toml`, and published packages declare the same
minimum through `rust-version`.

---

#### Python 3.13.12 with `uv` for the OpenHands server

**Recommended path on macOS, Windows, and Linux**
1. Visit the [uv installation docs](https://docs.astral.sh/uv/getting-started/installation/).
2. Follow the instructions there to install `uv` for your platform.
3. Install Python 3.13.12 with `uv python install 3.13.12`.
4. Verify `uv` with `uv --version`.
5. Verify Python with `python3.13 --version`, or the equivalent command on your platform.

**Alternative**
If you already have Python 3.13.12 installed, you can keep it and just install `uv`. If you need a manual Python installer, use the official [Python downloads page](https://www.python.org/downloads/).

<!-- BEGIN OPENSYMPHONY MANAGED MEMORY SYNC -->

## Implementation notes

The checkout pins the Rust toolchain used for formatting, linting and tests.

**Verification.** Compare `rustc --version` with the toolchain file and run `cargo check --locked`.

**Failure mode.** A different compiler can change diagnostics even when the lockfile is unchanged.

[`rust-toolchain.toml`](../rust-toolchain.toml)

<!-- END OPENSYMPHONY MANAGED MEMORY SYNC -->
