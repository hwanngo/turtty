//! Runs the suite against a fresh hub that is already listening:
//! `cargo run -p conformance --example hub -- http://localhost:8787 <setup code>`

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let (Some(origin), Some(code)) = (args.next(), args.next()) else {
        eprintln!("usage: hub <origin> <setup code>");
        std::process::exit(2);
    };
    conformance::run(&origin, &code, conformance::Unread::Kept).await;
    println!("{origin} passes the conformance suite");
}
