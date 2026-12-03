fn main() {
    // include_dir does not notice files added to the embedded skills tree.
    println!("cargo:rerun-if-changed=skills");
}
