#[cfg(test)]
mod tests {
    use serde_json::{from_str, to_string};

    #[test]
    fn settings_json_uses_ipc_shape_and_checks_syntax() {
        let json = r#"{"watermark":{"content":{"kind":"text","text":"İğdır \"şube\"\u0000\ud83c\udf0d","style":{"font":"arial","sizePt":36.125,"color":[1,2,3]},"opacity":1,"angleDeg":-2.0},"anchor":{"kind":"grid","index":4},"placement":"front","scope":{"kind":"pages","pages":[16777217]},"keep":"removable"},"numbers":null,"headerFooter":null,"foreignRemoval":false}"#;
        let info: crate::PageInfo = from_str(json).unwrap();
        let output = to_string(&info).unwrap();
        assert!(output.contains(r#"İğdır \"şube\"\u0000🌍"#));
        assert!(output.contains(r#""scope":{"kind":"pages","pages":[16777217]}"#));
        assert_eq!(from_str::<crate::PageInfo>(&output).unwrap(), info);
        for bad in [
            "null",
            "{} {}",
            r#"{"watermark":null,}"#,
            r#""\udc00""#,
            "01",
            "1.e2",
        ] {
            assert!(from_str::<crate::PageInfo>(bad).is_err());
        }
        let nested = "[".repeat(33) + &"]".repeat(33);
        assert!(from_str::<crate::PageInfo>(&nested).is_err());
    }
}
