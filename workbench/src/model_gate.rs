use super::*;

pub(crate) fn observe(kind:&str,screen:&vt100::Screen)->Value {
    let unknown=json!({"model":null,"reasoning":null,"model_source":"unverified"});
    if !empty_dispatch_prompt(kind,screen){return unknown}
    let lines=visible_prompt_lines(screen,8);
    let Some(i)=lines.iter().rposition(|s|idle_composer(kind,s)) else{return unknown};
    let tail=&lines[i+1..];
    let (name,effort)=match kind {
        "codex"=>{
            let Some((left,_))=tail.first().and_then(|s|s.split_once(" · ")) else{return unknown};
            let mut words=left.split_whitespace();
            let Some(model)=words.next().filter(|s|s.starts_with("gpt-") && s.bytes().all(|b|b.is_ascii_alphanumeric()||b".-_".contains(&b))) else{return unknown};
            let Some(level)=words.next() else{return unknown};
            if words.next().is_some(){return unknown}
            (model,level)
        }
        "agy"=>{
            let Some(row)=tail.last() else{return unknown};
            let parts:Vec<_>=row.split('·').map(str::trim).collect();
            let [mode,model,level]=parts.as_slice() else{return unknown};
            if !["auto","plan","accept edits"].iter().any(|m|*mode==*m||mode.strip_prefix("? for shortcuts").is_some_and(|s|s.trim()==*m))
                || !model.starts_with("Gemini ") || model.len()>64 || !model.bytes().all(|b|b.is_ascii_alphanumeric()||b".- ".contains(&b)){return unknown}
            (*model,*level)
        }
        _=>return unknown,
    };
    if !matches!(effort,"low"|"medium"|"high"|"xhigh"|"max"|"ultra"){return unknown}
    json!({"model":name,"reasoning":effort,"model_source":"live_footer"})
}

pub(super) fn check(rule:&Value,obs:&Value)->Result<()> {
    let fields=rule.as_object().context("Invalid model constraint")?;
    ensure!(fields.keys().all(|k|matches!(k.as_str(),"models"|"reasoning")),"Invalid model constraint");
    let choices=rule["models"].as_array().context("Invalid models")?;
    ensure!((1..=16).contains(&choices.len())&&choices.iter().all(|v|v.as_str().is_some_and(|s|!s.trim().is_empty()&&s.len()<=128)),"Invalid models");
    ensure!(obs["model"].is_string(),"model_unknown");
    ensure!(choices.contains(&obs["model"]),"model_mismatch");
    if let Some(level)=rule.get("reasoning"){
        ensure!(level.is_string(),"Invalid reasoning");
        ensure!(obs["reasoning"].is_string(),"reasoning_unknown");
        ensure!(obs["reasoning"]==*level,"reasoning_mismatch");
    }
    Ok(())
}
