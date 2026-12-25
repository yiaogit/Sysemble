//! The methods of design 0031 at the dispatch: their handlers, and what the
//! history says of them. A row names the installation or the image with a
//! mark of its own (`install:deb`, `image:deb`), so that it is never taken
//! for a workspace's; and it has the disc's file name, never its path: the
//! history is read by agents too.

use serde_json::Value;
use sysemble_api::{
    ApiError, EnvGrowParams, ImageGrowParams, InstallAttachParams, InstallDetachParams,
    InstallGrowParams, InstallListParams, InstallNameParams, InstallResumeParams,
    InstallStartParams, InstallStopParams, InstallWindowParams, MethodParams,
};

use super::dispatch::{encode, supervisor, RequestContext};
use crate::i18n::{fill, tr};
use crate::supervisor::window::INSTALL_KEY;
use crate::supervisor::Supervisor;

const IMAGE_KEY: &str = "image:";

fn answer<P: MethodParams, R: serde::Serialize>(
    context: &RequestContext<'_>,
    act: impl FnOnce(&Supervisor, P) -> Result<R, ApiError>,
) -> Result<Value, ApiError> {
    let params = context.parse_params::<P>()?;
    encode(act(supervisor(context)?, params)?)
}

pub(super) fn handle_start(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    answer(context, |s, p: InstallStartParams| s.install_start(&p))
}

pub(super) fn handle_list(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    answer(context, |s, p: InstallListParams| s.install_list(&p))
}

pub(super) fn handle_window(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    let lang = context.client.answer_lang();
    answer(context, |s, p: InstallWindowParams| {
        s.install_window(&p, lang)
    })
}

pub(super) fn handle_stop(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    answer(context, |s, p: InstallStopParams| s.install_stop(&p))
}

pub(super) fn handle_resume(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    answer(context, |s, p: InstallResumeParams| s.install_resume(&p))
}

pub(super) fn handle_attach(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    answer(context, |s, p: InstallAttachParams| s.install_attach(&p))
}

pub(super) fn handle_detach(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    answer(context, |s, p: InstallDetachParams| s.install_detach(&p))
}

pub(super) fn handle_grow(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    answer(context, |s, p: InstallGrowParams| s.install_grow(&p))
}

pub(super) fn handle_finish(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    answer(context, |s, p: InstallNameParams| s.install_finish(&p))
}

pub(super) fn handle_abandon(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    answer(context, |s, p: InstallNameParams| s.install_abandon(&p))
}

pub(super) fn handle_image_list(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    answer(context, |s, _: sysemble_api::ImageListParams| {
        Ok(s.image_list())
    })
}

pub(super) fn handle_image_rm(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    answer(context, |s, p: InstallNameParams| s.image_rm(&p))
}

pub(super) fn handle_image_grow(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    answer(context, |s, p: ImageGrowParams| s.image_grow(&p))
}

pub(super) fn handle_env_grow(context: &mut RequestContext<'_>) -> Result<Value, ApiError> {
    answer(context, |s, p: EnvGrowParams| s.env_grow(&p))
}

/// What the history's `target` is for a method about an installation or a
/// local image; `None` for every other method.
pub(super) fn target(method: &str, params: &Value) -> Option<String> {
    let mark = match method {
        // `image.export` and `image.import` (design 0034) are about other
        // images and have rows of their own.
        "image.list" | "image.rm" | "image.grow" => IMAGE_KEY,
        _ if method.starts_with("install.") => INSTALL_KEY,
        _ => return None,
    };
    let name = params.get("name").and_then(Value::as_str).unwrap_or("");
    Some(format!("{mark}{name}"))
}

/// The history's sentence about a request, in the language it is answered
/// in. Refused requests are recorded too, so nothing is taken for granted
/// about the parameters: without what a sentence needs there is none, and
/// the row has the method's own short form.
pub(super) fn sentence(method: &str, params: &Value) -> Option<String> {
    let text = |name: &str| params.get(name).and_then(Value::as_str);
    let number = |name: &str| params.get(name).and_then(Value::as_u64);
    let flag = |name: &str| params.get(name).and_then(Value::as_bool);
    let file = |path: &str| path.rsplit('/').next().unwrap_or("").to_string();
    if method == "env.grow" {
        return Some(fill(
            "工位主盘扩容到 {gb} GB",
            &[("gb", &number("disk_gb")?)],
        ));
    }
    if !method.starts_with("install.") && !method.starts_with("image.") {
        return None;
    }
    let name = text("name")?;
    let named = |sentence: &str| fill(sentence, &[("name", &name)]);
    Some(match method {
        "install.start" => fill(
            "开始安装 {name}：安装盘 {file}，盘 {gb} GB",
            &[
                ("name", &name),
                ("file", &file(text("iso")?)),
                ("gb", &number("disk_gb")?),
            ],
        ),
        "install.window" => match (text("action")?, flag("fullscreen")) {
            ("open", Some(true)) => named("打开安装 {name} 的窗口并全屏"),
            ("open", _) => named("打开安装 {name} 的窗口"),
            _ => named("收起安装 {name} 的窗口"),
        },
        "install.stop" if flag("force") == Some(true) => named("给安装机 {name} 断电"),
        "install.stop" => named("请安装机 {name} 关机"),
        "install.resume" if flag("disc")? => named("再起安装机 {name}，挂着安装盘"),
        "install.resume" => named("再起安装机 {name}，不带安装盘"),
        "install.attach" => match (text("image"), number("size_gb")) {
            (Some(image), _) => fill(
                if flag("readonly") == Some(false) {
                    "给安装机 {name} 挂上 U 盘镜像 {file}（可写）"
                } else {
                    "给安装机 {name} 挂上 U 盘镜像 {file}（只读）"
                },
                &[("name", &name), ("file", &file(image))],
            ),
            (None, Some(gb)) => fill(
                "给安装机 {name} 加一块 {gb} GB 的空盘",
                &[("name", &name), ("gb", &gb)],
            ),
            (None, None) => return None,
        },
        "install.detach" => fill(
            "从安装机 {name} 去掉盘 {disk}",
            &[("name", &name), ("disk", &text("disk")?)],
        ),
        "install.grow" => fill(
            "安装机 {name} 的主盘扩容到 {gb} GB",
            &[("name", &name), ("gb", &number("disk_gb")?)],
        ),
        "install.finish" => named("完成安装 {name}，存成本机镜像"),
        "install.abandon" => named("放弃安装 {name}，全部删掉"),
        "image.rm" => named("删除本机镜像 {name}"),
        "image.grow" => fill(
            "本机镜像 {name} 扩容到 {gb} GB",
            &[("name", &name), ("gb", &number("disk_gb")?)],
        ),
        _ => return None,
    })
}

/// What a request that went well adds to its sentence: which image came of
/// it.
pub(super) fn outcome(method: &str, result: &Value) -> Option<String> {
    if !matches!(method, "install.finish" | "image.grow") {
        return None;
    }
    let sha256 = result.get("sha256").and_then(Value::as_str)?;
    Some(format!("{}sha256 {sha256}", tr("，")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::answer_in;
    use serde_json::json;
    use sysemble_api::i18n::has_chinese;
    use sysemble_api::Lang;

    #[test]
    fn every_action_has_a_sentence_in_both_languages_and_none_has_a_path() {
        let name = |rest: Value| {
            let mut params = json!({"name": "deb"});
            for (key, value) in rest.as_object().unwrap() {
                params[key] = value.clone();
            }
            params
        };
        let cases = [
            (
                "install.start",
                name(json!({"iso": "/Users/me/secret/debian.iso", "disk_gb": 20})),
            ),
            ("install.window", name(json!({"action": "open"}))),
            (
                "install.window",
                name(json!({"action": "open", "fullscreen": true})),
            ),
            ("install.window", name(json!({"action": "close"}))),
            ("install.stop", name(json!({}))),
            ("install.stop", name(json!({"force": true}))),
            ("install.resume", name(json!({"disc": true}))),
            ("install.resume", name(json!({"disc": false}))),
            ("install.attach", name(json!({"size_gb": 8}))),
            (
                "install.attach",
                name(json!({"image": "/Users/me/secret/stick.img", "readonly": true})),
            ),
            (
                "install.attach",
                name(json!({"image": "/Users/me/secret/stick.img", "readonly": false})),
            ),
            ("install.detach", name(json!({"disk": "d1"}))),
            ("install.grow", name(json!({"disk_gb": 40}))),
            ("install.finish", name(json!({}))),
            ("install.abandon", name(json!({}))),
            ("image.rm", name(json!({}))),
            ("image.grow", name(json!({"disk_gb": 40}))),
            ("env.grow", json!({"env": "dev", "disk_gb": 40})),
        ];
        let mut said = std::collections::BTreeSet::new();
        for (method, params) in cases {
            for lang in Lang::ALL {
                let _lang = answer_in(lang);
                let sentence = sentence(method, &params)
                    .unwrap_or_else(|| panic!("nothing is said of {method} {params}"));
                assert_eq!(has_chinese(&sentence), lang == Lang::Zh, "{sentence}");
                assert!(!sentence.contains("secret"), "{sentence}");
                assert!(!sentence.contains('{'), "{sentence}");
                assert!(said.insert(sentence.clone()), "said twice: {sentence}");
            }
        }
    }

    #[test]
    fn parameters_that_make_no_sense_make_no_sentence_and_no_trouble() {
        for method in ["install.start", "install.attach", "image.grow", "env.grow"] {
            for params in [json!({}), json!([1]), json!({"name": 3}), Value::Null] {
                assert_eq!(sentence(method, &params), None, "{method} {params}");
            }
        }
        assert_eq!(sentence("env.up", &json!({"name": "deb"})), None);
        assert_eq!(target("env.up", &json!({"name": "deb"})), None);
        assert_eq!(target("env.grow", &json!({"env": "dev"})), None);
        for method in ["image.export", "image.import"] {
            let params = json!({"name": "deb", "image": "deb:1.0.0"});
            assert_eq!(target(method, &params), None);
            assert_eq!(sentence(method, &params), None);
        }
        assert_eq!(
            target("install.stop", &json!({"name": "deb"})).as_deref(),
            Some("install:deb")
        );
        assert_eq!(
            target("image.rm", &json!({"name": "deb"})).as_deref(),
            Some("image:deb")
        );
    }
}
