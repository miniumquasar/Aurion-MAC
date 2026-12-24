//! The audit-chain head kept outside the vault (WP02 item 4): in the application data folder,
//! and on macOS also in the login Keychain.

use super::*;

#[test]
fn a_vault_whose_trail_is_shorter_or_other_than_its_last_close_here_is_refused() {
    let mut env = env();
    let dir = with_app_data(&mut env);
    let view = env.create("Test.aurion").session;
    env.close(&view);
    let anchors: Vec<PathBuf> = std::fs::read_dir(dir.join("audit-anchor")).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(anchors.len(), 1);
    let file = &anchors[0];
    let reopened = env.open_with_passphrase("Test.aurion");
    env.close(&reopened);
    let written = std::fs::read_to_string(file).unwrap();
    // The tail cut: the anchored row is past the end of the trail.
    std::fs::write(file, r#"{"seq":999,"hash":"00"}"#).unwrap();
    assert_eq!(error_code(env.open("Test.aurion", json!({"kind": "passphrase", "text": PASS}))), "ChainCut");
    // The tail rewritten: the anchored row has another hash.
    let seq = written.split(['{', ',']).find_map(|part| part.strip_prefix(r#""seq":"#)).unwrap();
    std::fs::write(file, format!(r#"{{"seq":{seq},"hash":"{}"}}"#, "0".repeat(64))).unwrap();
    assert_eq!(error_code(env.open("Test.aurion", json!({"kind": "passphrase", "text": PASS}))), "ChainCut");
    // The anchor as written still opens the vault.
    std::fs::write(file, written).unwrap();
    env.open_with_passphrase("Test.aurion");
}

/// Touches the real login Keychain, so it runs only by hand: `cargo test -p aurion-l4-practice
/// keychain_head -- --ignored`. It removes its item at the end.
#[test]
#[ignore = "uses the login Keychain"]
fn with_a_keychain_head_a_cut_trail_is_refused_even_with_the_file_gone() {
    const SERVICE: &str = "AURION audit-chain head (test)";
    let mut env = env();
    let dir = with_app_data(&mut env);
    env.commands.set_anchor_keychain(SERVICE.to_owned());
    let view = env.create("Test.aurion").session;
    env.close(&view);
    let file = std::fs::read_dir(dir.join("audit-anchor")).unwrap().next().unwrap().unwrap().path();
    let name = file.file_stem().unwrap().to_str().unwrap().to_owned();
    let kept = aurion_l0_platform::keychain::read(SERVICE, &name).expect("the close kept the head");
    assert_eq!(kept, std::fs::read(&file).unwrap());
    // The trail cut and the file deleted to hide it: the Keychain still has the head.
    assert!(aurion_l0_platform::keychain::write(SERVICE, &name, br#"{"seq":999,"hash":"00"}"#));
    std::fs::remove_file(&file).unwrap();
    let refused = error_code(env.open("Test.aurion", json!({"kind": "passphrase", "text": PASS})));
    // The head as kept opens it again.
    assert!(aurion_l0_platform::keychain::write(SERVICE, &name, &kept));
    let reopened = env.open_with_passphrase("Test.aurion");
    env.close(&reopened);
    assert!(aurion_l0_platform::keychain::remove(SERVICE, &name));
    assert_eq!(refused, "ChainCut");
}
