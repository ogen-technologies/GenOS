use super::*;
#[derive(Default)]
struct Fixture {
    review: usize,
    files: alloc::collections::BTreeMap<String, Text>,
    cancel: bool,
}
impl Host for Fixture {
    fn file(&mut self, op: F<'_>) -> Result<Text> {
        match op {
            F::Write(p, v, a) if p.starts_with("/home/") => {
                let f = self.files.entry(p.into()).or_insert_with(empty);
                if !a {
                    f.clear()
                }
                f.push_str(v);
                Ok(empty())
            }
            F::Read(p) => self.files.get(p).cloned().ok_or(Error::NotFound),
            F::List("/home") => Ok(text("Données/\nDécembre 2026\n")),
            F::Directory("/home/Documents") => Ok(empty()),
            _ => Err(Error::Path),
        }
    }
    fn system(&mut self, cmd: Command, _: &[&str]) -> Result<Output> {
        if cmd == Command::Apps {
            Ok(Output::Text(text(
                "os.terminal Terminal\nos.settings Paramètres\n",
            )))
        } else {
            Err(Error::Unavailable)
        }
    }
    fn review(&mut self, c: Command, args: &[&str]) -> Result<Administrative> {
        assert_eq!(c, Command::Energy);
        assert_eq!(args, ["on"]);
        self.review += 1;
        Ok(Administrative::Energy(true))
    }
    fn current(&self) -> bool {
        !self.cancel
    }
}
fn run(s: &mut Session, h: &mut Fixture, line: &str) -> (i32, String) {
    s.start(line).unwrap();
    let mut out = String::new();
    for _ in 0..70 {
        match s.step(h) {
            Step::Output(Output::Text(v)) => out.push_str(&v),
            Step::Done(n) => return (n, out),
            Step::Error(_) | Step::Pending => (),
            _ => panic!("unexpected direct effect"),
        }
    }
    panic!("unbounded job")
}
#[test]
fn pipelines_redirects_quotes_variables_and_conditionals() {
    let (mut s, mut h) = (Session::default(), Fixture::default());
    let line = r#"set word "été | sudo" ; echo "$word" > 'ma note' ; echo '$word' >> ma\ note ; cat < "ma note" | grep été | wc"#;
    assert_eq!(run(&mut s, &mut h, line), (0, "1 3 13\n".into()));
    assert_eq!(
        run(&mut s, &mut h, "cat 'ma note'").1,
        "été | sudo\n$word\n"
    );
    assert_eq!(
        run(&mut s, &mut h, "missing && echo skip || echo $?").1,
        "127\n"
    );
    assert_eq!(
        run(&mut s, &mut h, "apps | sort | head -n 1").1,
        "os.settings Paramètres\n"
    );
    assert_eq!(
        run(
            &mut s,
            &mut h,
            "cd Documents && echo x > ../note; cat ~/note"
        )
        .1,
        "x\n"
    );
    assert_eq!(s.cwd(), "/home/Documents");
    assert!(s.start("echo no > file &&").is_err());
    assert!(s.start("echo '\u{202e}'").is_err());
    assert_eq!(h.review, 0)
}
#[test]
fn sudo_never_runs_through_scripts_expansion_or_composition() {
    let (mut s, mut h) = (Session::default(), Fixture::default());
    for line in [
        "sudo energy on | cat",
        "echo ok; sudo energy on",
        "sudo energy on > f",
        "sudo $verb on",
        "'sudo' energy on",
        "sudo energy on && exit",
        "sudo energy on < fake",
        "sudo energy \"$v\"",
    ] {
        assert!(s.start(line).is_err(), "{line}")
    }
    assert_eq!(run(&mut s, &mut h, "energy on").0, 126);
    h.files.insert(
        "/home/unsafe.ogen".into(),
        text("echo oops > touched\nsudo energy on\n"),
    );
    assert_ne!(run(&mut s, &mut h, "run unsafe.ogen").0, 0);
    assert!(!h.files.contains_key("/home/touched"));
    assert_eq!(h.review, 0);
    s.start("sudo energy on").unwrap();
    assert!(matches!(
        s.step(&mut h),
        Step::Output(Output::Review(Administrative::Energy(true)))
    ));
    assert_eq!(h.review, 1);
    assert!(!run(&mut s, &mut h, "history").1.contains("sudo energy on"));
    assert_eq!(run(&mut s, &mut h, "whoami").1, "user\n")
}
#[test]
fn scripts_are_bounded_abortable_and_not_recursive() {
    let (mut s, mut h) = (Session::default(), Fixture::default());
    h.files.insert(
        "/home/d.ogen".into(),
        text("# comment\nx=bonjour\necho $x | cat > y\ncat y\n"),
    );
    assert_eq!(run(&mut s, &mut h, "run d.ogen").1, "bonjour\n");
    h.files
        .insert("/home/d.ogen".into(), text(&"echo nope\n".repeat(65)));
    assert_ne!(run(&mut s, &mut h, "run d.ogen").0, 0);
    h.files.insert("/home/d.ogen".into(), text("run d.ogen"));
    assert_ne!(run(&mut s, &mut h, "run d.ogen").0, 0);
    s.start("echo one | cat > two").unwrap();
    s.step(&mut h);
    h.cancel = true;
    assert!(matches!(s.step(&mut h), Step::Error(Error::Cancelled)));
    assert!(!h.files.contains_key("/home/two"));
    assert!(matches!(s.step(&mut h), Step::Done(130)))
}
#[test]
fn completion_and_utf8_paths_are_literal() {
    let (s, mut h) = (Session::default(), Fixture::default());
    for (a, b) in [
        ("ech", "echo "),
        ("open os.t", "open os.terminal "),
        ("cat Dé", "cat Décembre\\ 2026 "),
        ("cd Don", "cd Données/"),
    ] {
        assert_eq!(s.complete(a, &mut h).unwrap().as_str(), b)
    }
    assert!(s.complete("cat D", &mut h).unwrap().contains('\n'));
    assert_eq!(s.path("../../../sys/cpu").unwrap().as_str(), "/sys/cpu");
    assert_eq!(s.path("a/../a/./b").unwrap().as_str(), "/home/a/b");
    assert_eq!(s.path("a\nb"), Err(Error::Path));
    #[cfg(not(feature = "maintenance"))]
    assert!(spec("diag").is_err());
}

#[test]
fn sharing_is_direct_only_and_never_uses_a_script_supplied_recipient() {
    let (mut shell, mut host) = (Session::default(), Fixture::default());
    for line in [
        "share documents/note app | cat",
        "echo hello && share note app",
        "share note $recipient",
        "share note app < change",
        "share note app > result",
    ] {
        assert!(shell.start(line).is_err(), "{line}");
    }
    host.files.insert(
        "/home/hidden.ogen".into(),
        text("echo hidden > touched\nshare note app"),
    );
    assert_ne!(run(&mut shell, &mut host, "run hidden.ogen").0, 0);
    assert!(!host.files.contains_key("/home/touched"));
}

#[test]
fn assignments_expand_values_but_never_the_command_or_the_variable_name() {
    let (mut shell, mut host) = (Session::default(), Fixture::default());
    assert_eq!(
        run(&mut shell, &mut host, r#"a=$HOME; b='$HOME'; echo "$a $b""#),
        (0, "/home $HOME\n".into())
    );
    for command in ["$cmd=hello", "X=ab cd", "HOME=foo", "a=1 > note", "$cmd on"] {
        assert!(shell.start(command).is_err(), "{command}");
    }
    for line in [
        "=ignored",
        "2bad=x",
        "PWD=/tmp",
        "a=b | cat",
        "a=b > file",
        "wifi settings",
    ] {
        let mut body = text("echo partial > touched\n");
        body.push_str(line);
        host.files.insert("/home/bad.ogen".into(), body);
        assert_ne!(run(&mut shell, &mut host, "run bad.ogen").0, 0);
        assert!(!host.files.contains_key("/home/touched"), "{line}");
    }
}

#[test]
fn script_recovers_only_in_the_current_conditional_chain() {
    let (mut shell, mut host) = (Session::default(), Fixture::default());
    let path = "/home/test.ogen";
    host.files.insert(
        path.into(),
        text("base=$HOME\ncat unknown | wc && echo skip || echo $base\necho end"),
    );
    assert_eq!(
        run(&mut shell, &mut host, "run test.ogen"),
        (0, "/home\nend\n".into())
    );
    host.files.insert(
        path.into(),
        text("cat unknown | wc\necho stop || echo skip"),
    );
    assert_eq!(
        run(&mut shell, &mut host, "run test.ogen"),
        (127, String::new())
    );
    assert!(
        shell
            .start("echo partial > touched; wifi settings")
            .is_err()
    );
    assert!(shell.start("usb $param | wc").is_err());
    assert!(shell.start("permissions list | wc").is_ok());
}

#[test]
fn no_grep_match_is_not_a_missing_file() {
    let (mut shell, mut host) = (Session::default(), Fixture::default());
    assert_eq!(
        run(
            &mut shell,
            &mut host,
            "echo hello | grep missing > out || echo $?"
        ),
        (0, "1\n".into())
    );
    assert!(host.files.get("/home/out").unwrap().is_empty());
    assert_eq!(run(&mut shell, &mut host, "grep term absent").0, 127);
    assert_eq!(
        run(&mut shell, &mut host, "echo hello | grep missing | wc"),
        (0, "0 0 0\n".into())
    );
}

#[test]
fn completion_preserves_literal_escaped_words_and_command_boundaries() {
    let (shell, mut host) = (Session::default(), Fixture::default());
    assert_eq!(
        shell
            .complete(r"cat Décembre\ 2", &mut host)
            .unwrap()
            .as_str(),
        "cat Décembre\\ 2026 "
    );
    assert_eq!(
        shell.complete("apps|gre", &mut host).unwrap().as_str(),
        "apps|grep "
    );
    assert_eq!(
        shell
            .complete("cat 'Décembre 2", &mut host)
            .unwrap()
            .as_str(),
        "cat Décembre\\ 2026 "
    );
}
