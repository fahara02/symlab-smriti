//! An S3 place in the configuration file: `kind = "s3"` with a `[place.s3]` table naming the
//! endpoint, the bucket and the environment variables that hold the keys. It is refused at
//! load unless sealed (`seal_key` and `seal_escrow`), with plain HTTP to another host, with
//! something other than a variable's name where the keys' variables belong, and with a kind and
//! a table that do not go together. Nothing is sent to any store.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stderr,
    clippy::too_many_lines,
    missing_docs,
    unused_results
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn fresh_folder(label: &str) -> PathBuf {
    let base = std::env::var_os("SMRITI_TEST_ROOT").map_or_else(std::env::temp_dir, PathBuf::from);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .subsec_nanos();
    let path = base.join(format!("smriti-cli-{label}-{}-{nanos}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    path
}

/// Two folder places and a third place whose own lines are `third`.
fn write_config(work: &Path, third: &str) -> PathBuf {
    let mut text = String::from(
        "home = \"home\"\nwriter = \"77000000-0000-4000-8000-000000000001\"\n\n\
         [settings]\ncopies_target = 2\n",
    );
    for (n, name) in ["one", "two", "offsite"].iter().enumerate() {
        text.push_str(&format!(
            "\n[[place]]\nname = \"{name}\"\nroot = \"places/{name}\"\n\
             id = \"70000000-0000-4000-8000-0000000000{n:02}\"\n\
             site = \"site-{n}\"\ndevice = \"disk-{name}\"\nvolume = \"disk-{name}-1\"\n"
        ));
    }
    text.push_str(third);
    let path = work.join("smriti.toml");
    fs::write(&path, text).unwrap();
    path
}

/// The `[place.s3]` table with `endpoint` and the secret's variable named `secret`.
fn table(endpoint: &str, secret: &str) -> String {
    format!(
        "\n[place.s3]\nendpoint = \"{endpoint}\"\nbucket = \"archive-copies\"\n\
         prefix = \"archive-1\"\naccess_key_env = \"OFFSITE_ACCESS_KEY\"\n\
         secret_key_env = \"{secret}\"\n"
    )
}

const SEALED: &str = "kind = \"s3\"\nseal_key = \"keys/offsite.key\"\n\
                      seal_escrow = \"keys/offsite.escrow\"\n";

fn verify(config: &Path) -> Output {
    let output = Command::new(env!("CARGO_BIN_EXE_smriti"))
        .arg("--config")
        .arg(config)
        .arg("verify")
        .output()
        .unwrap();
    eprintln!(
        "{}{}(exit {:?})",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
        output.status.code()
    );
    output
}

/// Asserts the configuration is refused at load with `words` in the message.
fn refused(work: &Path, third: &str, words: &str) {
    let output = verify(&write_config(work, third));
    assert_eq!(output.status.code(), Some(1), "{third}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains(words), "{words} in {stderr}");
}

// covers: REQ-CLI-018
#[test]
fn an_s3_place_is_refused_at_load_unless_sealed_local_and_named_by_variables() {
    let work = fresh_folder("s3-config");
    let local = "http://127.0.0.1:9000";
    let good = table(local, "OFFSITE_SECRET_KEY");
    refused(&work, &format!("kind = \"s3\"\n{good}"), "s3_not_sealed");
    refused(
        &work,
        &format!("kind = \"s3\"\nseal_key = \"keys/offsite.key\"\n{good}"),
        "s3_not_sealed",
    );
    refused(
        &work,
        &format!(
            "{SEALED}{}",
            table("https://store.example.net", "OFFSITE_SECRET_KEY")
        ),
        "s3_https_not_built_in",
    );
    refused(
        &work,
        &format!(
            "{SEALED}{}",
            table("http://store.example.net:9000", "OFFSITE_SECRET_KEY")
        ),
        "s3_plain_http_off_host",
    );
    refused(
        &work,
        &format!("{SEALED}{}", table(local, "invented/Secret+Value")),
        "s3_bad_variable_name",
    );
    refused(&work, SEALED, "needs a [place.s3] table");
    refused(
        &work,
        &format!("seal_key = \"k.key\"\nseal_escrow = \"k.escrow\"\n{good}"),
        "table needs kind",
    );
    let output = verify(&write_config(
        &work,
        &format!("kind = \"s3\"\nsealed = true\n{good}"),
    ));
    assert_eq!(
        output.status.code(),
        Some(0),
        "sealed with the home's data keys"
    );
    let output = verify(&write_config(&work, &format!("{SEALED}{good}")));
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("config ok: 3 places"), "{stdout}");
    assert!(
        !stdout.contains("places/offsite"),
        "no folder note for an S3 place"
    );
    fs::remove_dir_all(&work).unwrap();
}
