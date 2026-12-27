use clap::{Parser, ValueEnum};
use openhealth_archive::{run, Action, Config, Protocol};
use serde_json::Value;
use std::{fs, path::PathBuf};
#[derive(Parser)]
struct Args {
    #[arg(value_enum)]
    protocol: P,
    #[arg(value_enum)]
    action: A,
    url: String,
    #[arg(long)]
    path: Option<PathBuf>,
    #[arg(long)]
    query: Option<PathBuf>,
    #[arg(long)]
    uid: Option<String>,
    #[arg(long, default_value = "OPENHEALTH")]
    calling: String,
    #[arg(long, default_value = "ANY-SCP")]
    called: String,
}
#[derive(Clone, ValueEnum)]
enum P {
    Orthanc,
    Dicomweb,
    Dimse,
}
#[derive(Clone, ValueEnum)]
enum A {
    Search,
    Retrieve,
    Store,
    Worklist,
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a = Args::parse();
    if matches!(a.action, A::Retrieve) && a.query.is_some() {
        eprintln!("retrieve does not accept --query");
        std::process::exit(2)
    }
    let query = if let Some(p) = a.query {
        serde_json::from_slice(&fs::read(p)?)?
    } else {
        Value::Null
    };
    let c = Config {
        protocol: match a.protocol {
            P::Orthanc => Protocol::Orthanc,
            P::Dicomweb => Protocol::DicomWeb,
            P::Dimse => Protocol::Dimse,
        },
        action: match a.action {
            A::Search => Action::Search,
            A::Retrieve => Action::Retrieve,
            A::Store => Action::Store,
            A::Worklist => Action::Worklist,
        },
        endpoint: a.url,
        path: a.path,
        uid: a.uid,
        query,
        calling: a.calling,
        called: a.called,
    };
    match run(&c) {
        Ok(v) => println!("{}", serde_json::to_string_pretty(&v)?),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1)
        }
    }
    Ok(())
}
