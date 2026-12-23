fn main() {
    cc::Build::new()
        .file("c_src/vibe_core.c")
        .compile("vibe_core");
}
