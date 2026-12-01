export CC_wasm32_wasip1_threads=/Users/adamwilson/dev/reflex/toolchains/LLVM-23.1.1-macOS-ARM64/bin/clang
export AR_wasm32_wasip1_threads=/Users/adamwilson/dev/reflex/toolchains/LLVM-23.1.1-macOS-ARM64/bin/llvm-ar
export CFLAGS_wasm32_wasip1_threads="--target=wasm32-wasip1-threads --sysroot=/Users/adamwilson/dev/reflex/toolchains/wasi-sysroot-34.0 -pthread -matomics -mbulk-memory"
export CARGO_BUILD_JOBS=8
