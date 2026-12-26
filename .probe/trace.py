# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
p='crates/model/src/lib.rs'
s=open(p,encoding='utf-8').read()
a='    fn hit(sql: &str) {\n'
assert s.count(a)==1
s=s.replace(a,a+'''        if std::env::var_os("SQLBT").is_some() {
            let bt = std::backtrace::Backtrace::force_capture().to_string();
            let lines: Vec<&str> = bt.lines().collect();
            let ours: Vec<String> = lines.windows(2).filter(|w| (w[1].trim().starts_with("at ./src/") || w[1].contains("/crates/")) && !w[1].contains("/.cargo/")).map(|w| format!("  {} {}", w[0].trim().split_once(": ").map(|x| x.1).unwrap_or(""), w[1].trim().trim_start_matches("at ./").split("/crates/").last().unwrap_or(""))).filter(|l| !l.contains("model/src/lib.rs")).map(|l| l.chars().take(200).collect()).take(14).collect();
            println!("STMT {}\\n{}", sql.split_whitespace().collect::<Vec<_>>().join(" "), ours.join("\\n"));
        }
''')
open(p,'w',encoding='utf-8',newline='\n').write(s)
