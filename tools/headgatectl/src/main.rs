fn main() {
    if let Err(err) = headgatectl::run() {
        eprintln!("{err}");
        std::process::exit(1);
    }
}
