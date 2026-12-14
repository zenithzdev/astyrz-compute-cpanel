//! Operator helper: print an Argon2id hash in the format the panel stores.
//!
//! There is no e-mail delivery yet, so a forgotten password is reset by an operator:
//!
//! ```text
//! cargo run -p astyrz-auth --example hash-password -- 'NewPassword-1234'
//! psql "$DATABASE_URL" -c "update users set password_hash='<hash>', failed_logins=0, \
//!   locked_until=null where email='user@example.com'"
//! ```
fn main() {
    let Some(plain) = std::env::args().nth(1) else {
        eprintln!("usage: cargo run -p astyrz-auth --example hash-password -- '<password>'");
        std::process::exit(2);
    };
    match astyrz_auth::hash_password(&plain) {
        Ok(hash) => println!("{hash}"),
        Err(e) => {
            eprintln!("could not hash password: {e}");
            std::process::exit(1);
        }
    }
}
