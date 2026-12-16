use super::*;

pub(crate) fn observe(kind:&str,screen:&vt100::Screen)->Value {
    let unknown=json!({"model":null,"reasoning":null,"model_source":"unverified"});
    if !empty_dispatch_prompt(kind,screen){return unknown}
    let lines=visible_prompt_lines(screen,8);
    let Some(i)=lines.iter().rposition(|s|idle_composer(kind,s)) else{return unknown};
    parse_footer(kind,&lines[i+1..])
}

// After paste the empty prompt is gone. Only trust the final status row,
// never a model-like string embedded in the draft or earlier output.
pub(crate) fn matches_after_paste(kind:&str,screen:&vt100::Screen,expected:&Value)->bool {
    if expected["model"].as_str().is_none() || client_blocks_submission(kind,screen){return false}
    let lines=visible_prompt_lines(screen,usize::MAX);
    let marker=match kind {"codex"=>'›',"agy"=>'>',_=>return false};
    let Some(i)=lines.iter().rposition(|line|line.trim_start().starts_with(marker)) else{return false};
    let tail=&lines[i+1..];
    let Some((last,prior))=tail.split_last() else{return false};
    let last=if kind=="codex" && last.trim().strip_prefix('⚠').is_some_and(|s|{
        s.trim().split_once(' ').is_some_and(|(count,text)|count.parse::<u32>().is_ok()
            && matches!(text,"warning · f2 to view"|"warnings · f2 to view"))
    }){
        let Some(status)=prior.last() else{return false};
        status
    }else{last};
    if kind=="codex" && !last.contains(" · "){return false}
    parse_footer(kind,std::slice::from_ref(last))==*expected
}

fn parse_footer(kind:&str,tail:&[String])->Value {
    let unknown=json!({"model":null,"reasoning":null,"model_source":"unverified"});
    let (name,effort)=match kind {
        "codex"=>{
            let Some((left,_))=tail.first().and_then(|s|s.split_once(" · ")) else{return unknown};
            let Some((model,level))=left.trim().rsplit_once(' ') else{return unknown};
            // A display alias is part of the observed identity, never silently strip it.
            let base=if let Some((base,suffix))=model.split_once('\u{ff08}'){
                let Some(alias)=suffix.strip_suffix('\u{ff09}') else{return unknown};
                if alias.trim().is_empty() || model.len()>128 ||
                    !alias.chars().all(|c|c.is_alphanumeric() || " .-_".contains(c)){return unknown}
                base
            }else{model};
            if !base.starts_with("gpt-") || base.len()<=4 ||
                !base.bytes().all(|b|b.is_ascii_alphanumeric()||b".-_".contains(&b)){return unknown}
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

#[cfg(test)]
#[test]
#[ignore="requires isolated trusted project and a saved test conversation"]
fn observe_resumed_client()->Result<()>{
    let dir=std::env::var("MAID_TEST_PROJECT")?;
    let kind=std::env::var("MAID_TEST_CLIENT")?;
    let id=std::env::var("MAID_TEST_HISTORY")?;
    let args=match kind.as_str(){
        "codex"=>vec!["resume",id.as_str()],
        "agy"=>vec!["--sandbox","--conversation",id.as_str()],
        _=>bail!("Unsupported test client"),
    };
    let s=crate::session::Session::spawn_with_args(Path::new(&dir),&kind,32,160,Some(true),&[],&args)?;
    let mut skipped=false;
    for _ in 0..30{
        std::thread::sleep(Duration::from_millis(400));
        let parser=s.parser.lock().unwrap();
        if !skipped && target_hint(&kind,parser.screen())==Some("update_available") &&
            parser.screen().contents().contains("esc skip"){
            skipped=true;
            s.input(b"\x1b")?;
            continue
        }
        let obs=observe(&kind,parser.screen());
        if obs["model"].is_string(){eprintln!("{obs}");return Ok(())}
    }
    bail!("Unverified model")
}

#[test]
fn draft_footer_recheck(){
    for (kind,prompt,footer) in [
        ("codex","›","gpt-test（Lab 测试） medium · 90% left"),
        ("agy",">","? for shortcuts   auto · Gemini 4 Neon · medium")
    ]{
        let expected=parse_footer(kind,&[footer.into()]);
        for (suffix,ok) in [(footer.to_owned(),true),(footer.replace("medium","high"),false),
            (footer.replace("测试","另名").replace("Neon","Carbon"),false),(String::new(),false)] {
            let mut p=vt100::Parser::new(24,100,0);
            p.process(format!("{prompt} AWO task\r\n{footer}\r\n{}\r\n{suffix}","more text\r\n".repeat(10)).as_bytes());
            assert!(observe(kind,p.screen())["model"].is_null());
            assert_eq!(matches_after_paste(kind,p.screen(),&expected),ok,"{kind} {suffix}");
        }
    }
}

#[test]
fn codex_display_alias_is_pinned(){
    let read=|name:&str|{
        let mut p=vt100::Parser::new(12,120,0);
        p.process(format!("\u{203a} Ask Codex to do anything\r\n  {name} medium \u{b7} 80% left").as_bytes());
        observe("codex",p.screen())
    };
    let name="gpt-test\u{ff08}Lab AI \u{6d4b}\u{8bd5}\u{ff09}";
    let obs=read(name);
    assert_eq!(obs["model"],name);
    assert!(check(&json!({"models":[name],"reasoning":"medium"}),&obs).is_ok());
    assert!(check(&json!({"models":["gpt-test"]}),&obs).is_err());
    for invalid in ["gpt-test\u{ff08}unfinished","gpt-test extra","gpt-test\u{ff08}\u{ff09}"]{
        assert!(read(invalid)["model"].is_null());
    }
}

#[test]
fn codex_update_dot_blocks_delivery(){
    let mut p=vt100::Parser::new(12,120,0);
    p.process("Update available \u{b7} 0.177.3 \u{2192} 0.178.0\r\n\u{203a} 1. Update now (runs installer)\r\n  2. Skip\r\n  3. Skip until next version\r\nenter continue \u{b7} esc skip".as_bytes());
    assert_eq!(target_hint("codex",p.screen()),Some("update_available"));
}
