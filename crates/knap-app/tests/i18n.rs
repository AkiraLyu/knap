use std::process::Command;

fn knap() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_knap"));
    for key in ["KNAP_LANG", "LC_ALL", "LC_MESSAGES", "LANG"] {
        command.env_remove(key);
    }
    command
}

fn stdout(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn language_precedence_and_help_order() {
    let mut cmd = knap();
    cmd.arg("--help");
    let en = stdout(&mut cmd);
    assert!(en.contains("Usage:") && en.contains("--lang"));
    let zh = stdout(cmd.env("LANG", "zh_CN.UTF-8"));
    assert!(zh.contains("用法") && zh.contains("显示帮助"));
    assert_eq!(stdout(cmd.env("LC_MESSAGES", "en_GB.UTF-8")), en);
    assert_eq!(stdout(cmd.env("LC_ALL", "zh-Hans")), zh);
    assert_eq!(stdout(cmd.env("KNAP_LANG", "en")), en);
    assert_eq!(stdout(cmd.arg("--lang=zh-CN")), zh);
    assert_eq!(stdout(knap().args(["--lang", "zh", "-h"])), zh);
    assert_eq!(
        stdout(knap().env("LANG", "zh").args(["--lang", "en", "--help"])),
        en
    );
    assert_eq!(stdout(knap().env("LANG", "fr_FR.UTF-8").arg("--help")), en);
    assert_eq!(stdout(knap().args(["--help", "--", "--lang=zh"])), en);
    assert_eq!(
        stdout(knap().args(["--lang", "zh", "-V"])),
        stdout(knap().arg("--version"))
    );
}

#[test]
fn localized_diagnostics_preserve_exit_codes_and_paths() {
    for (lang, args, code, expected) in [
        ("en", vec!["--lang", "invalid"], 2, "en or zh-CN"),
        ("zh", vec!["--theme", "night"], 2, "可选值为 dark, light"),
        ("en", vec!["--lang=zh-CN", "--width"], 2, "请为 --width"),
        ("en", vec!["--scale", "inf"], 2, "expected a finite number"),
        ("zh", vec!["--zoom", "NaN"], 2, "请输入有限数值"),
        (
            "zh",
            vec!["--lang", "en", "--unknown"],
            2,
            "unexpected argument",
        ),
        (
            "zh",
            vec!["--css", "样式.css", "missing-笔记.md"],
            1,
            "无法读取文档 missing-笔记.md",
        ),
    ] {
        let output = knap().env("LANG", lang).args(args).output().unwrap();
        let err = String::from_utf8(output.stderr).unwrap();
        assert_eq!(output.status.code(), Some(code), "{err}");
        assert!(err.contains(expected), "{err}");
        assert!(output.stdout.is_empty());
    }
}
