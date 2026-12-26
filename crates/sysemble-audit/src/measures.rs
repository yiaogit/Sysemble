//! The one published list of requirements that holds for every operating
//! system, whoever made it and from whatever: the draft European standard
//! ETSI EN 304 626 V1.0.1 (2026-08), "Cybersecurity requirements for
//! operating systems". It asks for 51 measures and says of each how it is
//! assessed.
//!
//! The rules and rows of this crate name the measures they have to do with.
//! This table is the other direction: what of each measure can be examined at
//! all, and from where, so that nobody takes the part a disk can answer for
//! the whole. The sentences are this project's own; the standard's text is
//! not repeated, and its numbers can still change until it is adopted.

use crate::catalogue::{Text, RULES};

/// How the references name it, before the measure.
pub const STANDARD: &str = "ETSI EN 304 626 V1.0.1 (draft)";

/// What the standard's own assessment of a measure takes (its clause 6). None
/// is answered by a look at the disk alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Examined {
    /// Reading what the maker has written, and nothing else.
    ByDocuments,
    /// Reading it, and holding it against the public lists of known
    /// weaknesses.
    AgainstKnown,
    /// Reading it, and holding the programs or settings against it as they
    /// are; they are on the disk.
    AsItIs,
    /// Trying something in the running system. A look at the disk may still
    /// show that it can hardly hold.
    Running(Text),
}

/// One measure of the standard.
#[derive(Debug, Clone, Copy)]
pub struct Measure {
    /// `MI-ISO-7`.
    pub id: &'static str,
    /// What it asks for, in one sentence.
    pub says: Text,
    pub examined: Examined,
    /// Which systems, or which part of what they do, it is for, where the
    /// measure itself says so.
    pub only: Option<Text>,
}

const fn both(en: &'static str, zh: &'static str) -> Text {
    Text { en, zh }
}

macro_rules! measures {
    ($($id:literal, $en:literal / $zh:literal, $how:expr $(, only $only_en:literal / $only_zh:literal)?;)*) => {
        &[$(Measure {
            id: $id,
            says: both($en, $zh),
            examined: $how,
            only: measures!(@only $($only_en / $only_zh)?),
        }),*]
    };
    (@only) => { None };
    (@only $en:literal / $zh:literal) => { Some(both($en, $zh)) };
}

use Examined::{AgainstKnown, AsItIs, ByDocuments};

const fn running(en: &'static str, zh: &'static str) -> Examined {
    Examined::Running(both(en, zh))
}

/// All 51, in the order of the standard.
pub const MEASURES: &[Measure] = measures![
    "MI-KEVM", "It is written down how known, exploitable weaknesses are dealt with" / "写明已知的、可被利用的漏洞怎样处理",
        AgainstKnown;
    "MI-KEVT", "Before a release somebody tests for known, exploitable weaknesses" / "发布之前测过已知的、可被利用的漏洞",
        running("Install it anew and test the gravest of the known ones", "装一台新的，从已知漏洞里挑最要紧的来试");
    "MI-RRIS", "What risk for other devices is left is written down" / "写明对别的设备还剩什么风险",
        ByDocuments;
    "MI-MNET", "What the system sends into the network is kept within limits" / "系统往网络上发的东西有限度",
        AsItIs;
    "MI-ADEF", "From the start, whoever wants what matters has to be allowed to" / "出厂状态下，碰要紧的东西要先得到许可",
        running("Try to reach each of them as nobody in particular", "不以任何身份去碰每一样要紧的东西");
    "MI-PDDI-1", "Every interface for debugging and managing is written down" / "写明每一个调试与管理的入口",
        running("Close each as the documents say, then try it without permission", "照文档关掉每一个，再不经许可去试"),
        only "What is made to be built into other products" / "要装进别的产品里的";
    "MI-PDDI-2", "Programs on the system cannot use those interfaces without permission" / "系统里的程序没有许可就用不了这些入口",
        running("Try them as an ordinary user", "以普通用户的身份去用");
    "MI-PDDI-3", "Nor can anybody over the network" / "从网络上来的也用不了",
        running("Ask every port from outside", "从外面把每个端口都问一遍"),
        only "What can be debugged or managed over the network" / "能经网络调试或管理的";
    "MI-KEVD", "It is written down how to update safely, also the first time" / "写明怎样安全地更新，包括第一次使用时",
        ByDocuments,
        only "What can be updated" / "能更新的";
    "MI-KEVA", "Safe updates work from the start" / "出厂就能安全地更新",
        running("Let it update itself", "让它自己更新一次"),
        only "What can be updated" / "能更新的";
    "MI-SCUE", "Updates that the surroundings it runs in hand to it can be taken in" / "它所在的环境（例如单位的管理系统）送来的更新，收得进来",
        running("Offer it an update that can be checked and one that cannot", "给它一份验得明的更新，和一份验不明的");
    "MI-SUVI", "An update is checked for its origin and for damage before it is installed" / "装更新之前，核对来源与完整",
        running("Offer it a changed update, and one signed by somebody else", "给它一份被改过的，和一份别人签的"),
        only "What can be updated" / "能更新的";
    "MI-SUDP", "Nobody goes back to an old version unnoticed" / "没有许可退不回旧版本",
        running("Offer it an older version", "给它一份旧版本"),
        only "What can be updated" / "能更新的";
    "MI-SUAR", "Going back on purpose needs permission" / "有意退回旧版本，要得到许可",
        running("Ask for it as an ordinary user", "以普通用户的身份要求退回"),
        only "What lets its users go back to an old version" / "让用户退回旧版本的";
    "MI-RAUT", "A service elsewhere that it relies on proves who it is" / "它依赖的远端服务要证明自己是谁",
        running("Put another service in its place, change what it says, and say it once more", "换一个冒充的服务，改动它说的话，把旧的话重放一遍"),
        only "What relies on data processing elsewhere" / "靠远端处理数据的";
    "MI-AUTH-1", "Whoever wants to use the system logs in first" / "要用系统，先登录",
        running("Try every way in without logging in", "每个入口都试一次不登录"),
        only "What people or administrators log in to" / "有登录入口的";
    "MI-AUTH-2", "What is not for everybody needs the right to it" / "不是给所有人用的功能，要有相应的权限",
        running("Try it as an ordinary user", "以普通用户的身份去用"),
        only "What people or administrators log in to" / "有登录入口的";
    "MI-LCKT", "Guessing passwords is slowed down or stopped" / "猜口令会被拖慢或挡住",
        running("Give wrong passwords one after another", "接连输错口令"),
        only "What people or administrators log in to" / "有登录入口的";
    "MI-CRED", "Passwords and keys are kept safe, and weak ones refused" / "口令与钥匙保管得好，太弱的不收",
        running("Set a weak password", "设一个很弱的口令"),
        only "What stores or takes passwords or keys" / "存着、或者收口令与钥匙的";
    "MI-ACCS", "Who may do what is as it was written down" / "谁能做什么，与写明的一致",
        running("For each right, once as somebody who has it and once as somebody who has not", "每项权限各试两次：有权的人一次，没有的一次"),
        only "What gives different rights to different users" / "不同的人有不同权限的";
    "MI-PRIV", "Rights are kept apart, and nobody gets more without asking for them" / "权限分开，谁也不能不声不响地变大",
        running("Try to become more than one is", "试着让自己的权限变大"),
        only "What has more than one level of rights" / "权限不止一级的";
    "MI-SESS", "A session is over when it is ended" / "会话结束了就真的结束",
        running("Use one again after logging out", "退出之后再用一次"),
        only "What keeps people logged in" / "登录后保持着会话的";
    "MI-ACSD", "Others cannot read or change stored data" / "存下来的数据，别人读不到也改不了",
        running("Read and write another user's files", "去读、去写另一个用户的文件");
    "MI-ENST", "Stored data can be encrypted" / "存下来的数据可以加密",
        running("Turn it on and read the disk from another machine", "打开它，再从另一台机器读这块盘"),
        only "What stores data of its users" / "存着用户数据的";
    "MI-CDTX", "What it sends of its users cannot be read by others" / "它发出去的用户数据，别人读不到",
        running("Listen beside it", "在旁边听"),
        only "What it sends by itself, not what its user does" / "它自己发的，不含用户自己的操作";
    "MI-RRDC", "What risk is left for sent data is written down" / "写明发出去的数据还剩什么风险",
        ByDocuments,
        only "What it sends by itself, not what its user does" / "它自己发的，不含用户自己的操作";
    "MI-ENTX", "Sent data is encrypted" / "发出去的数据是加密的",
        running("Listen beside it", "在旁边听"),
        only "What it sends by itself, not what its user does" / "它自己发的，不含用户自己的操作";
    "MI-CRYP", "The cryptography is up to date" / "用的密码学不过时",
        AsItIs;
    "MI-DCST", "Damage to stored data is noticed" / "存下来的数据坏了，察觉得到",
        running("Damage a stored block", "弄坏存着的一块");
    "MI-INTS", "Where stored data is sealed, it is sealed properly" / "存下来的数据若有防篡改，用的是合格的办法",
        running("See which mechanism the running system uses", "看运行着的系统用的是哪一种办法"),
        only "What seals stored data" / "给存下来的数据加了防篡改的";
    "MI-INTT", "Changes to sent data are noticed" / "发出去的数据被改动，察觉得到",
        running("Change it on the way", "在路上改动它"),
        only "What it sends by itself, not what its user does" / "它自己发的，不含用户自己的操作";
    "MI-DJST", "It is written down which data is used and why" / "写明用到哪些数据、为什么",
        running("Let it run as delivered and list the data it takes in", "照出厂的样子让它跑，列出它用到的数据");
    "MI-AVNT", "Its network keeps working under a flood" / "被大量请求冲击时，网络功能还在",
        running("Send one", "真的冲一次");
    "MI-CSFR", "What matters is started again when it fails" / "要紧的服务坏了会重新起来",
        running("Kill it", "把它杀掉");
    "MI-RLIM", "Nobody can use up what all need" / "谁也不能把大家要用的占光",
        running("Try to use up memory, processes and disk as an ordinary user", "以普通用户的身份去占光内存、进程与硬盘");
    "MI-PRIO", "What matters goes first" / "要紧的先来",
        running("Measure it under load", "在重负荷下量");
    "MI-RRDS", "What risk of overload is left is written down" / "写明被冲垮的风险还剩多少",
        ByDocuments;
    "MI-RTDL", "Protection does not make it miss its deadlines" / "防护不会让它错过时限",
        running("Measure the deadlines with the protections on", "防护都开着，量时限"),
        only "What promises deadlines" / "写明了时限的";
    "MI-RTRY", "It gets by when a service elsewhere is away" / "远端服务不在时，它应付得过去",
        running("Take the service away", "把那个服务拿掉"),
        only "What relies on data processing elsewhere" / "靠远端处理数据的";
    "MI-ISO-1", "Between the parts of the system there are boundaries that hold" / "系统各部分之间有守得住的边界",
        running("At each boundary, once with permission and once without", "每道边界各试两次：有许可一次，没有一次");
    "MI-ISO-2", "One process cannot touch another's memory or devices" / "一个进程碰不到另一个的内存与设备",
        running("Try to read another's memory", "去读另一个进程的内存"),
        only "What runs more than one process at a time" / "同时跑不止一个进程的";
    "MI-ISO-3", "Nor can one user's processes touch another user's" / "一个用户的进程碰不到另一个用户的",
        running("Signal, trace and read another user's process", "对另一个用户的进程发信号、跟踪、读取"),
        only "What has more than one account" / "不止一个账户的";
    "MI-ISO-4", "One user's data is closed to another from the start" / "出厂状态下，用户之间的数据互相看不到",
        running("Read a new user's files as another new user", "建两个新用户，互相去读"),
        only "What has more than one account" / "不止一个账户的";
    "MI-ISO-5", "There are different rights for different things" / "不同的事要不同的权限",
        running("Try each level without its permission", "每一级都试一次没有许可的"),
        only "General purpose systems" / "通用的系统";
    "MI-ISO-6", "The processor's side channels are closed where that matters" / "该堵的处理器侧信道堵上了",
        running("Read what the kernel says of each", "读内核对每一种的说明");
    "MI-ISO-7", "Programs are built so that mistakes are harder to exploit" / "程序编译时带上防护，错误更难被利用",
        AsItIs,
        only "Programs in a language that is compiled" / "用要编译的语言写的程序";
    "MI-LOGG", "What matters for security is logged, and no secrets are in the log" / "与安全有关的事记进日志，日志里没有秘密",
        running("Make each of them happen and read the log", "让每一种都发生一次，再读日志");
    "MI-SDEL", "What a user deletes for good cannot be had back from the system" / "用户彻底删掉的，经这个系统再也拿不回来",
        running("Write something, delete it for good, and ask the system for it", "写进一样东西，彻底删掉，再向系统要它"),
        only "What keeps things users write" / "用户能存东西进去的";
    "MI-RRSD", "What may be left after deleting is written down" / "写明删除之后还可能剩下什么",
        ByDocuments,
        only "What keeps things users write" / "用户能存东西进去的";
    "MI-SDRF", "Users can take out their own data safely" / "用户能安全地取走自己的数据",
        running("Do it, and try somebody else's", "取一次自己的，再试一次别人的"),
        only "What keeps things users write" / "用户能存东西进去的";
    "MI-SDTR", "It is written down how data is protected on its way to another system" / "写明数据搬到别的系统时怎样保护",
        running("Move data to another system, and try to read and change it on the way", "真的搬一次，在路上试着读、试着改"),
        only "What lets users move their data to another system" / "用户能把数据搬到别处的";
];

/// `MI-ISO-7` out of a reference, when it names a measure of this standard.
pub fn measure_of(reference: &str) -> Option<&str> {
    reference.strip_prefix(STANDARD)?.strip_prefix(": ")
}

/// The rules that have to do with the measure `id`, in the catalogue's order.
pub fn rules_about(id: &str) -> Vec<&'static str> {
    RULES
        .iter()
        .filter(|rule| {
            rule.references
                .iter()
                .any(|reference| measure_of(reference) == Some(id))
        })
        .map(|rule| rule.id)
        .collect()
}

/// The whole table for people, in Markdown: `docs/method/measures.md`.
pub fn as_markdown() -> String {
    let mut table = String::from(HEAD);
    for measure in MEASURES {
        let answered = match measure.examined {
            Examined::ByDocuments => "只读文档".to_string(),
            Examined::AgainstKnown => "读文档，再对照公开的漏洞名单".to_string(),
            Examined::AsItIs => "看程序或设置，再对照文档".to_string(),
            Examined::Running(how) => format!("让系统跑起来：{}", how.zh),
        };
        let only = measure.only.map_or("—", |only| only.zh);
        table.push_str(&format!(
            "| {} | {} | {only} | {answered} | {} |\n",
            measure.id,
            measure.says.zh,
            asked_of_the_disk(measure.id)
        ));
    }
    table
}

const HEAD: &str = "\
# 对所有操作系统的 51 项要求：哪些能从盘上说点什么

欧洲正在制定的操作系统安全标准 [ETSI EN 304 626 V1.0.1（草案，2026 年 8 月）]\
(https://www.etsi.org/deliver/etsi_en/304600_304699/304626/01.00.01_20/en_304626v010001ev.pdf)\
不问系统是谁造的、用什么造的。它有 51 项措施，每一项都写了怎样评定。

- **不是每个系统都要做到 51 项**：专用的系统起码要做到 7 项，通用的 26 项；另有十二种情形（例如连着公共网络、\
便携的机器会丢会被偷），各自再加几项。“只管”一栏是措施自己写明的范围，“—”是没有写。
- **“怎样才能答”是照草案自己的评定办法归的**：5 项只读文档，1 项读文档再对照公开的漏洞名单，\
3 项看程序或设置再对照文档，42 项要让系统跑起来。没有一项光看盘就能答完。
- **“看盘能先说的”是我们的规则**：它们说不成立，是那一项在这个系统上做得不够的一个迹象；\
它们说通过，那一项仍然没有答完。“—”是现在一条也没有。
- 这不是符合性的声明。草案还没有定稿，编号会变。要求那一栏是我们自己的说法，不是标准的原文。
- 本页由程序写出，不手改：`cargo run -p sysemble-audit --example look -- --measures`。

| 编号 | 要求 | 只管 | 怎样才能答 | 看盘能先说的 |
| --- | --- | --- | --- | --- |
";

/// The rules that have to do with the measure `id`, and how many rows of
/// those that are tables.
fn asked_of_the_disk(id: &str) -> String {
    let mut asked: Vec<(&str, usize)> = Vec::new();
    for one in crate::requirements() {
        if !one
            .references
            .iter()
            .any(|reference| measure_of(reference) == Some(id))
        {
            continue;
        }
        let row = usize::from(one.id.is_some());
        match asked.last_mut().filter(|(rule, _)| *rule == one.rule) {
            Some((_, rows)) => *rows += row,
            None => asked.push((one.rule, row)),
        }
    }
    if asked.is_empty() {
        return "—".to_string();
    }
    let said: Vec<String> = asked
        .iter()
        .map(|(rule, rows)| match rows {
            0 => format!("`{rule}`"),
            _ => format!("`{rule}` 的 {rows} 行"),
        })
        .collect();
    said.join("、")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn the_page_for_people_is_what_the_table_says() {
        let page = include_str!("../../../docs/method/measures.md");
        assert!(
            page == as_markdown(),
            "docs/method/measures.md is out of date: cargo run -p sysemble-audit --example look -- --measures > docs/method/measures.md"
        );
    }

    #[test]
    fn the_table_has_each_of_the_51_once() {
        assert_eq!(MEASURES.len(), 51);
        let names: BTreeSet<&str> = MEASURES.iter().map(|measure| measure.id).collect();
        assert_eq!(names.len(), 51);
        assert!(names.iter().all(|name| name.starts_with("MI-")));
        for measure in MEASURES {
            assert!(!measure.says.en.is_empty() && !measure.says.zh.is_empty());
        }
    }

    /// Counted by the standard's own assessment; docs/design/0039-method.md
    /// says these numbers.
    #[test]
    fn how_many_take_what_is_what_the_paper_says() {
        let count = |wanted: fn(&Examined) -> bool| {
            MEASURES.iter().filter(|one| wanted(&one.examined)).count()
        };
        assert_eq!(count(|how| *how == Examined::ByDocuments), 5);
        assert_eq!(count(|how| *how == Examined::AgainstKnown), 1);
        assert_eq!(count(|how| *how == Examined::AsItIs), 3);
        assert_eq!(count(|how| matches!(how, Examined::Running(_))), 42);
    }

    #[test]
    fn a_reference_names_a_measure_of_the_table_or_none() {
        assert_eq!(
            measure_of("ETSI EN 304 626 V1.0.1 (draft): MI-ISO-7"),
            Some("MI-ISO-7")
        );
        assert_eq!(measure_of("NIST SP 800-53: AC-6(5)"), None);
        for rule in RULES {
            for reference in rule.references {
                if reference.starts_with("ETSI") {
                    let id = measure_of(reference).unwrap_or_else(|| panic!("{reference}"));
                    assert!(
                        MEASURES.iter().any(|measure| measure.id == id),
                        "{}: {id}",
                        rule.id
                    );
                }
            }
        }
    }

    /// A measure that only documents answer has no rule: a look at a disk
    /// must not seem to say something about it.
    #[test]
    fn no_rule_claims_what_only_documents_answer() {
        for measure in MEASURES {
            if matches!(
                measure.examined,
                Examined::ByDocuments | Examined::AgainstKnown
            ) {
                assert_eq!(rules_about(measure.id), [""; 0], "{}", measure.id);
            }
        }
    }
}
