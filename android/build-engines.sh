#!/usr/bin/env bash
# Builds the arm64 speech engines for android/build-apk.py on Linux:
# CrispASR with Vulkan, and Parakeet. Needs git, cmake, ninja, a C++ compiler and the Android NDK.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
cache="$here/.cache"
sdk="${ANDROID_HOME:-$HOME/Android/Sdk}"
ndk="${ANDROID_NDK_HOME:-$(ls -d "$sdk"/ndk/* | sort -V | tail -1)}"
jobs="${CARGO_BUILD_JOBS:-2}"
mkdir -p "$cache"

fetch() { # folder, address, tag or branch
    [ -d "$cache/$1" ] || git clone --depth 1 --recurse-submodules --shallow-submodules --branch "$3" "$2" "$cache/$1"
}

# CMake refuses a build folder that was made at another place, as after moving the project.
# The old one is kept until the new one works.
fresh_if_moved() { # folder
    local made
    made="$(sed -n 's/^CMAKE_CACHEFILE_DIR:INTERNAL=//p' "$1/CMakeCache.txt" 2>/dev/null | tr -d '\r')" || true
    if [ -z "$made" ] || [ "$made" -ef "$1" ]; then return; fi
    echo "$1 was made in $made: building it again"
    rm -rf "$1-moved"
    mv "$1" "$1-moved"
    moved="$1"
}
built() {
    [ -z "$moved" ] || rm -rf "$moved-moved"
    moved=
}
moved=
trap '[ -z "$moved" ] || { rm -rf "$moved"; mv "$moved-moved" "$moved"; }' EXIT

android=(-G Ninja "-DCMAKE_TOOLCHAIN_FILE=$ndk/build/cmake/android.toolchain.cmake"
    -DANDROID_ABI=arm64-v8a -DANDROID_PLATFORM=android-29 -DCMAKE_BUILD_TYPE=Release -DGGML_NATIVE=OFF)

fetch CrispASR https://github.com/CrispStrobe/CrispASR v0.8.61
fetch Vulkan-Headers https://github.com/KhronosGroup/Vulkan-Headers vulkan-sdk-1.4.370.0
fetch SPIRV-Headers https://github.com/KhronosGroup/SPIRV-Headers vulkan-sdk-1.4.370.0
patch="$here/patches/adreno-vulkan.patch"
if ! git -C "$cache/CrispASR/ggml" apply --reverse --check --ignore-whitespace "$patch" 2>/dev/null; then
    git -C "$cache/CrispASR/ggml" apply --ignore-whitespace "$patch"
fi
fresh_if_moved "$cache/spirv-build"
cmake -S "$cache/SPIRV-Headers" -B "$cache/spirv-build" -G Ninja "-DCMAKE_INSTALL_PREFIX=$cache/spirv"
cmake --install "$cache/spirv-build"
built
fresh_if_moved "$cache/vulkan-arm64"
cmake -S "$cache/CrispASR" -B "$cache/vulkan-arm64" "${android[@]}" -DBUILD_SHARED_LIBS=ON \
    -DCRISPASR_BUILD_EXAMPLES=OFF -DCRISPASR_BUILD_TESTS=OFF -DCRISPASR_BUILD_SERVER=OFF -DGGML_VULKAN=ON \
    "-DSPIRV-Headers_DIR=$cache/spirv/share/cmake/SPIRV-Headers" \
    "-DVulkan_INCLUDE_DIR=$cache/Vulkan-Headers/include" \
    "-DVulkan_GLSLC_EXECUTABLE=$ndk/shader-tools/linux-x86_64/glslc"
cmake --build "$cache/vulkan-arm64" --target crispasr-lib --parallel "$jobs"
built

# The processor part again for newer cores. The app picks one of them when it loads the engine.
# Not with +fp16: it adds up in half precision, which can change the text.
for feature in dotprod i8mm; do
    arch=armv8.2-a+dotprod
    [ "$feature" = i8mm ] && arch=$arch+i8mm
    fresh_if_moved "$cache/cpu-$feature-arm64"
    cmake -S "$cache/CrispASR" -B "$cache/cpu-$feature-arm64" "${android[@]}" -DBUILD_SHARED_LIBS=ON \
        -DCRISPASR_BUILD_EXAMPLES=OFF -DCRISPASR_BUILD_TESTS=OFF -DCRISPASR_BUILD_SERVER=OFF "-DGGML_CPU_ARM_ARCH=$arch"
    cmake --build "$cache/cpu-$feature-arm64" --target ggml-cpu --parallel "$jobs"
    built
done

if [ ! -d "$cache/parakeet" ]; then
    git clone https://github.com/mudler/parakeet.cpp "$cache/parakeet"
    git -C "$cache/parakeet" checkout 5c9b0fbbd8e611d88e47d7e1ebae9bca9b447e8f
    git -C "$cache/parakeet" submodule update --init --recursive
fi
patch="$here/patches/parakeet-threads.patch"
if ! git -C "$cache/parakeet" apply --reverse --check --ignore-whitespace "$patch" 2>/dev/null; then
    git -C "$cache/parakeet" apply --ignore-whitespace "$patch"
fi
# One build for every phone, and two for newer cores, as above.
for build in parakeet: parakeet-dotprod:armv8.2-a+dotprod parakeet-i8mm:armv8.2-a+dotprod+i8mm; do
    folder="$cache/${build%%:*}-arm64"
    fresh_if_moved "$folder"
    cmake -S "$cache/parakeet" -B "$folder" "${android[@]}" -DBUILD_SHARED_LIBS=OFF \
        -DPARAKEET_SHARED=ON -DPARAKEET_BUILD_CLI=OFF -DPARAKEET_BUILD_SERVER=OFF -DPARAKEET_BUILD_TESTS=OFF \
        -DGGML_OPENMP=OFF "-DGGML_CPU_ARM_ARCH=${build#*:}" \
        "-DCMAKE_SHARED_LINKER_FLAGS=-Wl,--exclude-libs,ALL -Wl,-Bsymbolic"
    cmake --build "$folder" --target parakeet --parallel "$jobs"
    built
done
