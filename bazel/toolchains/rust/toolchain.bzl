"""The Rust toolchains, with the version and edition that Cargo.toml names."""

load("@rules_rust//rust/private:repositories.bzl", "rust_register_toolchains")
load("@toml.bzl", "toml")

# The musl toolchains ask for @llvm's libc, or they would match glibc platforms too.
_TARGETS = {
    "aarch64-apple-darwin": ["@platforms//os:macos", "@platforms//cpu:aarch64"],
    "x86_64-apple-darwin": ["@platforms//os:macos", "@platforms//cpu:x86_64"],
    "aarch64-unknown-linux-gnu": ["@platforms//os:linux", "@platforms//cpu:aarch64"],
    "aarch64-unknown-linux-musl": ["@platforms//os:linux", "@platforms//cpu:aarch64", "@llvm//constraints/libc:musl"],
    "x86_64-unknown-linux-gnu": ["@platforms//os:linux", "@platforms//cpu:x86_64"],
    "x86_64-unknown-linux-musl": ["@platforms//os:linux", "@platforms//cpu:x86_64", "@llvm//constraints/libc:musl"],
}

def _host_triple(os):
    cpu = "aarch64" if os.arch.lower() in ["aarch64", "arm64"] else "x86_64"
    return cpu + ("-apple-darwin" if "mac" in os.name.lower() else "-unknown-linux-gnu")

def _impl(ctx):
    package = toml.decode(ctx.read(Label("//:Cargo.toml")))["workspace"]["package"]
    host = {_host_triple(ctx.os): "rust_host"}
    rust_register_toolchains(
        hub_name = "rust_toolchains",
        edition = package["edition"],
        versions = [package["rust-version"]],
        toolchain_triples = host,
        extra_target_triples = _TARGETS,
        rustfmt_toolchain_triples = host,
    )
    return ctx.extension_metadata(reproducible = True)

rust_from_cargo = module_extension(
    implementation = _impl,
    os_dependent = True,
    arch_dependent = True,
)
