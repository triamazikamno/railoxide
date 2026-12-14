use std::fs;

use serde_json::{Value, json};

use super::{INDEX, load};

const ADDRESS: &str = "0x00000000000000000000000000000000000000ab";

fn registry() -> (tempfile::TempDir, Value) {
    let dir = tempfile::tempdir().unwrap();
    let index = json!({format!("eip155:1:{ADDRESS}"): "token.json"});
    fs::write(dir.path().join(INDEX), index.to_string()).unwrap();
    let doc = json!({
        "context": {"contract": {"deployments": [{"chainId": 1, "address": ADDRESS}]}},
        "display": {"formats": {"transfer(address to,uint256 amount)": {
            "fields": [{"path":"amount", "params":{"threshold":"25"}}]
        }}}
    });
    (dir, doc)
}

#[test]
fn field_overrides_preserve_order_and_resolve_against_the_merged_document() {
    let (dir, mut doc) = registry();
    let base = json!({
        "display": {
            "definitions": {"payment": {"format":"tokenAmount", "params":{"tokenPath":"@.to","threshold":"10"}}},
            "formats": {"transfer(address to,uint256 amount)": {
                "intent":"Send",
                "fields": [{"path":"to"}, {"path":"amount", "$ref":"$.display.definitions.payment"}]
            }}
        }
    });
    doc["includes"] = json!("base.json");
    doc["display"]["definitions"] = json!({"payment":{"label":"Total"}});
    fs::write(dir.path().join("base.json"), base.to_string()).unwrap();
    fs::write(dir.path().join("token.json"), doc.to_string()).unwrap();
    let (descriptors, _) = load(dir.path()).unwrap();
    let formats = &descriptors["token.json"].resolved().unwrap()["display"]["formats"];
    assert_eq!(
        formats["transfer(address to,uint256 amount)"],
        json!({"intent":"Send","fields":[
            {"path":"to"},
            {"path":"amount","label":"Total","format":"tokenAmount",
             "params":{"tokenPath":"@.to","threshold":"25"}}
        ]})
    );
}

#[test]
fn invalid_inputs_fail_at_the_indexed_source() {
    let (dir, mut doc) = registry();
    doc["display"]["formats"] = json!({"transfer(address to,uint256 amount)":{
        "intent":"Send","fields":[{"path":"amount","label":"Amount"}]
    }});
    let path = dir.path().join("token.json");
    fs::write(&path, doc.to_string()).unwrap();
    let validate = || {
        let (sources, _) = load(dir.path())?;
        crate::compile(&sources)
    };
    validate().unwrap();
    let outside = tempfile::NamedTempFile::new_in(dir.path().parent().unwrap()).unwrap();
    fs::write(outside.path(), "{}").unwrap();
    let filename = outside.path().file_name().unwrap().to_str().unwrap();
    fs::write(
        dir.path().join("base.json"),
        r#"{"includes":"./token.json"}"#,
    )
    .unwrap();
    for (key, bad) in [
        ("includes", json!("missing.json")),
        ("includes", json!("https://example.org/base.json")),
        ("includes", json!(format!("../{filename}"))),
        ("includes", json!("base.json")),
        ("defs", json!({"$ref":"$.missing"})),
        ("defs", json!({"$ref":"https://example.org/base.json"})),
        (
            "defs",
            json!({"a":{"$ref":"$.defs.b"},"b":{"$ref":"$.defs.a"}}),
        ),
        (
            "context",
            json!({"contract":{"deployments":[{"chainId":2,"address":ADDRESS}]}}),
        ),
        (
            "context",
            json!({"contract":{"deployments":[{"chainId":1,"address":ADDRESS},{"chainId":2,"address":ADDRESS}]}}),
        ),
    ] {
        let mut invalid = doc.clone();
        invalid[key] = bad;
        fs::write(&path, invalid.to_string()).unwrap();
        let Err(error) = validate() else {
            panic!("accepted {invalid}");
        };
        assert!(format!("{error:#}").contains("token.json"));
    }

    // Both keys would otherwise parse to a valid descriptor after last-wins.
    let duplicate = doc
        .to_string()
        .replace("\"display\":", "\"display\":{},\"display\":");
    fs::write(path, duplicate).unwrap();
    assert!(load(dir.path()).is_err());
}
