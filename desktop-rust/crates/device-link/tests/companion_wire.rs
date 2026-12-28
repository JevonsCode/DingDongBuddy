use dingdong_device_link::wire::{Cipher, MAX_FRAME_BYTES, Pairing, data_frame, replaced};
use serde_json::json;
use url::Url;
// Synthetic interoperable vectors published with the PWA / Android protocol tests.
const KEY: &str = "q2v9Jx0rTzM8bW1kLs7nPf4aYc6eHd3uGi5oRj2lKwE";
const ENVELOPE: &str = "0e93Tv4XtS2Q3Xbpoa6ztZLvNKQg18Up8WFPN0DauFzGe67pNiNTFl1SHPtomVcgvGbOVLlEBM38GSNenKmLuJS15Vbun6etd0d5hciRbWoVWCLvEAa3rCdCLMs8GPdU5bjb-gBDJ234NNd69ti7adZt7zKp0MHkR6Lkvy_K4nhX_ujzp8adDRSYP9f9wy0J";
const VERSION_QR: &str = "eyJ2ZXJzaW9uIjoxLCJyb29tIjoiQWJDZEVmR2hJaktsTW5PcFFyU3RVdiIsInNlY3JldCI6InEydjlKeDByVHpNOGJXMWtMczduUGY0YVljNmVIZDN1R2k1b1JqMmxLd0UiLCJyZWxheSI6Imh0dHBzOi8vZGluZ2RvbmcueG4tLW04dHh1LmNvbSIsImhvc3RJZCI6Imhvc3QtMSIsImhvc3ROYW1lIjoi5bel5L2c55S16ISRIn0";

#[test]
fn compatible_with_existing_pwa_and_android_vectors() -> anyhow::Result<()> {
    let cipher = Cipher::new(KEY)?;
    let message = cipher.open(ENVELOPE)?;
    assert_eq!(message["type"], "agent.completed");
    assert_eq!(message["notificationKind"], "attention");
    assert_eq!(message["silent"], true);
    assert_eq!(
        Pairing::parse_input(&format!("#pair={VERSION_QR}"))?.host_name,
        "工作电脑"
    );
    let other = Pairing::new(
        "computer",
        "测试工作站",
        &Url::parse("https://relay.example/path/")?,
    )?;
    let qr = other.qr_url(&Url::parse("https://tester.example/app/")?)?;
    let imported = Pairing::parse_input(qr.as_str())?;
    assert_eq!(imported.room, other.room);
    let endpoint = other.socket_url(true)?;
    assert_eq!(
        endpoint.as_str(),
        format!("wss://relay.example/path/v1/rooms/{}?side=host", other.room)
    );
    assert!(endpoint.fragment().is_none());
    let sealed = other
        .cipher()?
        .seal(&json!({"type":"clipboard.upsert","text":"你好"}))?;
    assert_eq!(imported.cipher()?.open(&sealed)?["text"], "你好");
    assert!(cipher.open(&sealed).is_err());
    let mut damaged = ENVELOPE.to_owned();
    damaged.replace_range(15..16, "A");
    assert!(cipher.open(&damaged).is_err());
    assert!(cipher.open(&"a".repeat(MAX_FRAME_BYTES + 1)).is_err());
    assert!(data_frame(&"字".repeat(100_000)).is_err());
    assert!(replaced(1008, "Replaced by a newer connection"));
    assert!(!replaced(1000, ""));
    Ok(())
}
