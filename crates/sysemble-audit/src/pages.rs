//! Pages for people that are written by this program: every way to have
//! something started that is known here (`docs/method/ways.md`), and what of the
//! places where somebody would look for mistakes the exam puts some
//! (`docs/method/places.md`).

use crate::catalogue::find;
use crate::exam::left_out::{for_all, Answer, Because, LeftOut, OfARule, Place, Places, DRAWN};
use crate::facts::startup::{Known, WAYS};
use crate::rules::startup::LOOKED_FOR;

const HEAD: &str = "\
# 开机时让东西跑起来的写法：我们认得的

规则说“我们认得的几种启动写法里，没有出现这份名单上的程序”，认得的就是下面这些。\
表里没有的写法，规则不知道，也不会说；那是漏报的一个来处，\
见[论证](../design/0039-method.md)定理 1 和定理 5。

- **读**：命令读得出来，规则逐条看。
- **说**：命令本来读得出来，我们没有读。报告点出是哪个文件，用到它的规则回答“没有答案”。
- **注**：那个文件是一个程序或一份镜像，它会做什么，盘上没有写。报告点出它的名字，回答只管其余的。

规则说的是系统启动时的样子。停止一个服务、让它重读设置、关机、睡眠、更新软件包或整个系统的时候才做的事，不是启动的一部分：读得出来的照样算，因为下一次启动时它已经做过了；只有跑起来才知道的，只写在报告的“没有看的”里，不让规则失去答案。

本页由程序写出，不手改：`cargo run -p sysemble-audit --example look -- --ways`。

| 写法 | 写在哪里 | 怎样对待 |
| --- | --- | --- |
";

const NAMES: &str = "
## 名单上的程序

按名字认，也认指到它们的软链接。换了名字、做同样事情的程序，规则不知道。

| 做什么 | 名字 |
| --- | --- |
";

/// The page docs/method/ways.md.
pub fn ways_page() -> String {
    let mut page = String::from(HEAD);
    for (way, place, known) in WAYS {
        let known = match known {
            Known::Read => "读",
            Known::Said => "说",
            Known::Noted => "注",
        };
        page.push_str(&format!("| {way} | {place} | {known} |\n"));
    }
    page.push_str(NAMES);
    for (does, names) in LOOKED_FOR {
        let names: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
        page.push_str(&format!("| {does} | {} |\n", names.join(", ")));
    }
    page
}

const PLACES: &str = "\
# 错误会在哪里，考核埋过没有

一条规则说“通过”之前，先要经过考核：在这块盘的拷贝里故意放进它该找出来的错误，看它报不报。\
放一个错误，下面叫“埋”。没有埋过的地方，规则漏看了也不会有人知道，所以要一处一处写明。

该埋在哪里，不由写规则的人自己说。下面的 {all} 处，是一个没有看过任何代码的人写的：\
他只看了每条规则的那句话，和八个系统的文件清单，写下那种错误在真的系统上会出现在哪里。

**{all} 处里，{planted} 处埋过，{left} 处没有埋。**

埋过的 {planted} 处：{whole} 处整处都埋；{part} 处埋了一部分，没埋的那部分写明了理由；\
{same} 处和另一处说的是同一样东西，埋在那里。

没有埋的 {left} 处，理由有这几种：

";

const HOW_TO_READ: &str = "
引号里的英文，是报告给这种错误起的名字。写着“抽签”的，说的是目录：错误埋在哪些目录里由抽签决定，\
这些目录都在签里，抽到了埋哪几种，写在那张表下面。

本页由程序写出，不手改：`cargo run -p sysemble-audit --example look -- --places docs/method/places.json`。
";

/// What each reason is called, and what that means.
const REASONS: &[(Because, &str, &str)] = &[
    (
        Because::Said,
        "规则自己会说答不了",
        "见到这样的东西，它回答“没有答案”，或者在附注里点名，不会当作没事。",
    ),
    (Because::Unseen, "盘上看不出来", "是对是错，光看盘分不清。"),
    (
        Because::Harmless,
        "不算错",
        "放在那里什么也不会发生，或者本来就该那样。",
    ),
    (
        Because::NotAsked,
        "那句话不问",
        "规则说的不是这个。由别的规则来问的，写明了是哪一条。",
    ),
    (
        Because::NotYet,
        "还没有做到",
        "本来应该埋，可是规则还没有学会看，或者考核还不会放。这些是已经知道的缺口。",
    ),
];

/// A text that somebody wrote, with nothing in it that would make a table or a
/// letter of another kind.
fn plain(text: &str) -> String {
    let mut plain = String::new();
    for letter in text.chars() {
        if "\\`*_{}[]<>|~$#".contains(letter) {
            plain.push('\\');
        }
        plain.push(letter);
    }
    plain
}

/// `x` stands for whatever is there.
fn paths<'a>(all: impl Iterator<Item = &'a str>) -> String {
    let one = |path: &str| {
        let parts = path
            .split('/')
            .map(|part| if part == "x" { "*" } else { part });
        format!("`{}`", parts.collect::<Vec<_>>().join("/"))
    };
    all.map(one).collect::<Vec<_>>().join("、")
}

/// The reason for a part of a place, or for all of it. `at` are the directories
/// of that place.
fn reason(row: &LeftOut, at: &[String]) -> String {
    let its = at.iter().filter(|at| row.touches(at));
    let its: Vec<&str> = its.map(String::as_str).collect();
    let why = plain(row.why);
    match (its.is_empty(), row.only) {
        (_, []) => why,
        (true, only) => format!("{}：{why}", paths(only.iter().copied())),
        (false, _) if its.len() == at.len() => why,
        _ => format!("{}：{why}", paths(its.into_iter())),
    }
}

/// How often each answer was given.
#[derive(Default)]
struct Count {
    whole: usize,
    part: usize,
    /// Of these, where the rest should be planted and is not yet.
    part_to_come: usize,
    same: usize,
    left: Vec<Because>,
}

fn cell(rule: &OfARule, place: &Place, count: &mut Count) -> Option<String> {
    let reasons =
        |rows: &[&LeftOut]| -> String { rows.iter().map(|row| reason(row, &place.at)).collect() };
    Some(match rule.answer(place)? {
        Answer::Planted(kinds, rest) => {
            let kinds: Vec<String> = kinds.iter().map(|kind| format!("“{kind}”")).collect();
            let how = match kinds.is_empty() {
                true => "抽签".to_string(),
                false => kinds.join("、"),
            };
            match rest.is_empty() {
                true => {
                    count.whole += 1;
                    format!("埋了：{how}")
                }
                false => {
                    count.part += 1;
                    let to_come = |row: &&LeftOut| row.because == Because::NotYet;
                    count.part_to_come += usize::from(rest.iter().any(to_come));
                    format!("埋了一部分：{how}。没有埋的：{}", reasons(&rest))
                }
            }
        }
        Answer::Same(same) => {
            count.same += 1;
            let (id, begins) = same.other;
            let other = match id == rule.rule {
                true => format!("本表的“{}……”", plain(begins)),
                false => format!("“{}”那条规则的“{}……”", find(id)?.title.zh, plain(begins)),
            };
            format!("埋在同一样东西那里：{other}。{}", plain(same.why))
        }
        Answer::LeftOut(rows) => {
            let because = rows.iter().map(|row| row.because).max()?;
            count.left.push(because);
            let (_, name, _) = REASONS.iter().find(|(one, ..)| *one == because)?;
            format!("没有埋，{name}：{}", reasons(&rows))
        }
    })
}

/// The page docs/method/places.md, out of docs/method/places.json and of what
/// the exam says that it plants.
pub fn places_page(places: &[u8]) -> Result<String, String> {
    let places: Places = serde_json::from_slice(places).map_err(|error| error.to_string())?;
    let mut count = Count::default();
    let mut tables = String::new();
    for rule in &places.rules {
        let title = find(&rule.rule).map(|rule| rule.title.zh);
        let title = title.ok_or_else(|| format!("there is no rule {}", rule.rule))?;
        let left = count.left.len();
        let mut rows = String::new();
        for place in &rule.counts {
            let cell = cell(rule, place, &mut count);
            let cell = cell.ok_or_else(|| format!("{}: {}: no answer", rule.rule, place.place))?;
            let (at, why) = (plain(&place.place), plain(&place.why));
            rows.push_str(&format!("| {at} | {why} | {cell} |\n"));
        }
        let (all, left) = (rule.counts.len(), count.left.len() - left);
        let planted = all - left;
        tables.push_str(&format!(
            "\n## {title}\n\n规则 `{}`：{all} 处，埋过 {planted} 处，没有埋 {left} 处。\n\n\
             | 那种错误会在哪里 | 为什么在那里 | 埋过没有 |\n| --- | --- | --- |\n{rows}",
            rule.rule
        ));
        if let Some((_, kinds)) = DRAWN.iter().find(|(id, _)| *id == rule.rule) {
            let kinds: Vec<String> = kinds.iter().map(|kind| format!("“{kind}”")).collect();
            let kinds = kinds.join("、");
            tables.push_str(&format!("\n抽签抽到一个目录，埋的是其中一种：{kinds}。\n"));
        }
        let besides = rule.besides();
        if !besides.is_empty() {
            tables.push_str("\n他没有列进去，这条规则也不埋的地方：\n\n");
            for row in besides {
                let at = match row.only {
                    [] => plain(row.place),
                    only => paths(only.iter().copied()),
                };
                tables.push_str(&format!("- {at}：{}\n", plain(row.why)));
            }
        }
    }
    let planted = count.whole + count.part + count.same;
    let left = count.left.len();
    let mut page = PLACES.to_string();
    for (name, number) in [
        ("{all}", planted + left),
        ("{planted}", planted),
        ("{left}", left),
        ("{whole}", count.whole),
        ("{part}", count.part),
        ("{same}", count.same),
    ] {
        page = page.replace(name, &number.to_string());
    }
    for (because, name, means) in REASONS {
        let number = count.left.iter().filter(|one| *one == because).count();
        page.push_str(&format!("- {number} 处，{name}：{means}\n"));
    }
    let more = count.part_to_come;
    page.push_str(&format!(
        "\n只埋了一部分的里面，有 {more} 处没埋的那部分也是还没有做到。\n"
    ));
    page.push_str(HOW_TO_READ);
    for row in for_all() {
        let at = paths(row.only.iter().copied());
        page.push_str(&format!("\n所有的规则都不在 {at} 里埋：{}\n", row.why));
    }
    Ok(page + &tables)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_page_about_places_is_what_the_lists_say() {
        let places = include_bytes!("../../../docs/method/places.json");
        let page = super::places_page(places).unwrap();
        assert!(
            page == include_str!("../../../docs/method/places.md"),
            "docs/method/places.md is out of date: cargo run -p sysemble-audit --example look -- --places docs/method/places.json > docs/method/places.md"
        );
    }

    #[test]
    fn the_page_for_people_is_what_the_table_says() {
        let page = include_str!("../../../docs/method/ways.md");
        assert!(
            page == super::ways_page(),
            "docs/method/ways.md is out of date: cargo run -p sysemble-audit --example look -- --ways > docs/method/ways.md"
        );
    }
}
