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
    let command=args.next();let first=args.next();let second=args.next();
    if args.next().is_some(){return ExitCode::from(2)}
    match (command.as_deref(),first,second) {
        (None | Some("--help") | Some("-h"), None,None) => {
            println!("calamus [--version | demo]\n  demo: run a volatile transaction and query");
        }
        (Some("--version" | "-V"), None,None) => println!("calamus {}", env!("CARGO_PKG_VERSION")),
        (Some("demo"), None,None) => {
            if let Err(error) = demo() {
                eprintln!("demo failed: {error:?}");
                return ExitCode::FAILURE;
            }
        }
        (Some("check"),Some(path),None)=>{
            let result=(||{let db=Database::open_file(path)?;let snapshot=db.snapshot()?;println!("integrity OK: {:?}",snapshot.tree().storage_stats()?);println!("history: {:?}",db.history_stats()?);Ok::<(),calamus::TxnError>(())})();
            if let Err(e)=result{eprintln!("check failed: {e:?}");return ExitCode::FAILURE}
        }
        (Some("backup"|"compact"),Some(path),Some(destination))=>{
            let result=(||{let db=Database::open_file(path)?;let report=db.backup_to(destination)?;println!("{report:?}");Ok::<(),calamus::TxnError>(())})();
            if let Err(e)=result{eprintln!("copy failed: {e:?}");return ExitCode::FAILURE}
        }
        _ => {
            eprintln!("unknown command; use --help");
            return ExitCode::from(2);
        }
    }
    ExitCode::SUCCESS
}
