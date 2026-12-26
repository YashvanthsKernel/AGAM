# Agam Toolchain Guide

Agam keeps machine-specific paths out of `.cargo/config.toml` so the workspace builds cleanly on Windows, macOS, and Linux.

## Windows Development Machine (Verified)

| Tool | Version | Path |
| --- | --- | --- |
| Rust (`rustc` / `cargo`) | `1.100.0` (`stable-x86_64-pc-windows-msvc`) | Managed via `rustup` (`rust-toolchain.toml` pins `1.100.0`) |
| Git | `2.55.0.windows.3` | On `PATH` |
| Visual Studio 2022 Community MSVC | `14.44.35207` | `C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Tools\MSVC\14.44.35207` |
| CMake | `4.5.2` | `C:\Program Files\CMake\bin\cmake.exe` |
| LLVM / Clang | `23.1.7` | `C:\Program Files\LLVM\bin\clang.exe` |
| `libclang` (bindgen) | `23.1.7` | `C:\Program Files\LLVM\bin\libclang.dll` |
| CUDA Toolkit (`nvcc`) | `13.5` (`V13.5.37`) | `C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA\v13.5\bin\nvcc.exe` |
| GPU | NVIDIA RTX 4050 Laptop GPU (`6141 MiB`) | — |
| Ollama | Local install | `C:\Users\YASH-LOQ\AppData\Local\Programs\Ollama\ollama.exe` |

### PowerShell Tips for Native / CUDA Builds

Default workspace builds (`cargo check --workspace`, `cargo test --workspace`) do **not** require CMake, LLVM, or CUDA because heavy C/C++/CUDA crates (`whisper-rs`, `sherpa-rs`, `opus`) are feature-gated.

In a new shell opened before `PATH` refreshes (or if `bindgen` cannot locate `libclang.dll`), set these environment variables in PowerShell:

```powershell
$env:PATH = "C:\Program Files\CMake\bin;C:\Program Files\LLVM\bin;$env:PATH"
$env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
$env:CMAKE = "C:\Program Files\CMake\bin\cmake.exe"
```

For CUDA-accelerated `whisper-rs` (`--features agam-asr/asr-whisper-cuda`):

```powershell
$env:CUDA_PATH = "C:\Program Files\NVIDIA GPU Computing Toolkit\CUDA\v13.5"
$env:PATH = "$env:CUDA_PATH\bin;$env:PATH"
cargo check -p agam-asr --features asr-whisper-cuda
```

> **Note:** On Windows with CUDA 13.5 and MSVC 14.44, check `whisper-rs` / `whisper.cpp` compatibility flags if building from source; keep `CMAKE_CUDA_ARCHITECTURES=89` (Ada Lovelace / RTX 4050) if you want faster CUDA compilation.

## macOS

Install Xcode Command Line Tools and CMake (`brew install cmake llvm`) only when enabling optional local inference features (`asr-whisper`, `asr-sherpa`).

## Linux

Install `build-essential`, `pkg-config`, `cmake`, `libclang-dev`, and platform audio/UI headers (`libasound2-dev`, `libpulse-dev`, `libx11-dev`, `libxcb1-dev`, `libxkbcommon-dev`, `libwayland-dev`, `libssl-dev`) as needed.
