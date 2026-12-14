use calamus::{Database, plan::{Expr, Query, plan}, exec::execute};
use std::{env, process::ExitCode};

fn demo() -> Result<(), calamus::TxnError> {
    let db = Database::default();
    let mut tx = db.begin()?;
    tx.put(b"assignment/1".to_vec(), b"Math homework".to_vec())?;
    tx.put(b"assignment/2".to_vec(), b"History reading".to_vec())?;
    let generation = tx.commit()?;
    let p = plan(Query { predicate: Expr::KeyPrefix(b"assignment/".to_vec()), limit: None });
    println!("Volatile demo, generation {}", generation.0);
    for (key, value) in execute(&db.snapshot()?, &p)? {
        println!("{} = {}", String::from_utf8_lossy(&key), String::from_utf8_lossy(&value));
    }
    Ok(())
}

fn main() -> ExitCode {
    let mut args = env::args().skip(1);
    match (args.next().as_deref(), args.next()) {
        (None | Some("--help") | Some("-h"), None) => {
            println!("calamus [--version | demo]\n  demo: run a volatile transaction and query");
        }
        (Some("--version" | "-V"), None) => println!("calamus {}", env!("CARGO_PKG_VERSION")),
        (Some("demo"), None) => {
            if let Err(error) = demo() {
                eprintln!("demo failed: {error:?}");
                return ExitCode::FAILURE;
            }
        }
        _ => {
            eprintln!("unknown command; use --help");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
