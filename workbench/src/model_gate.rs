use super::*;
use crate::adapters::idle_composer;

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
    // A collapsed paste has no user text below its placeholder. Read physical
    // rows so a full-width path cannot swallow the next piece of the footer.
    if kind=="codex" {
        let rows=screen.rows(0,screen.size().1).map(|r|r.trim().to_owned())
            .filter(|r|!r.is_empty()).collect::<Vec<_>>();
        if let Some(i)=rows.iter().rposition(|r|r.starts_with('›')){
            if rows[i].starts_with("› [Pasted Content "){
                let Some(n)=rows[i].strip_prefix("› [Pasted Content ").and_then(|r|r.strip_suffix(" chars]")) else{return false};
                if n.parse::<usize>().ok().is_none_or(|v|v==0){return false}
                let mut footer=&rows[i+1..];
                // Wide Codex composers draw a full-width bottom rule before the model.
                if footer.first().is_some_and(|row|row.chars().count()==usize::from(screen.size().1)
                    && row.chars().all(|c|c=='─')){
                    footer=&footer[1..];
                }
                let has_hint=footer.last().is_some_and(|s|codex_hint(s));
                if has_hint{
                    footer=&footer[..footer.len()-1];
                }
                if footer.is_empty() || footer.len()>4 || parse_footer(kind,&footer[..1])!=*expected{return false}
                if footer.len()==1{return true}
                if footer[1..].iter().any(|r|r.starts_with("gpt-") || r.contains('⚠')){return false}
                // Offline providers omit usage counters. A long project path can
                // push the end of the truncated conversation title to row two.
                if has_hint && footer.len()==2 && footer[1].ends_with('…')
                    && !footer[1].contains('·') && !footer[1].contains("gpt-")
                    && footer[0].split_once(" · ").and_then(|(_,rest)|rest.split_once(" · "))
                        .is_some_and(|(path,title)|!title.is_empty() && !title.ends_with('…')
                            && (path.contains('/') || path.contains('\\'))){
                    return true
                }
                return codex_usage_tail(footer.last().unwrap())
                    && (footer.len()==2 || footer[1..footer.len()-1].iter().all(|r|!r.contains(" · ") || r.contains('/') || r.contains('\\')));
            }
        }
    }

    let lines=visible_prompt_lines(screen,usize::MAX);
    let marker=match kind {"codex"=>'›',"agy"=>'>',_=>return false};
    let Some(i)=lines.iter().rposition(|line|line.trim_start().starts_with(marker)) else{return false};
    let tail=&lines[i+1..];
    let Some((last,prior))=tail.split_last() else{return false};
    let (last,prior)=if kind=="codex" && last.trim().strip_prefix('⚠').is_some_and(|s|{
        s.trim().split_once(' ').is_some_and(|(count,text)|count.parse::<u32>().is_ok()
            && matches!(text,"warning · f2 to view"|"warnings · f2 to view"))
    }){
        let Some(status)=prior.split_last() else{return false};
        status
    }else{(last,prior)};
    // Codex can lay out the title and usage counters on a separate visual row.
    // Only accept the adjacent model row with a complete usage continuation.
    let last=if kind=="codex" && codex_usage_tail(last) {
        let Some(status)=prior.last() else{return false};
        status
    }else{last};
    if kind=="codex" && !last.contains(" · "){return false}
    parse_footer(kind,std::slice::from_ref(last))==*expected
}

fn codex_hint(row:&str)->bool {
    let text=row.strip_prefix("esc latest").or_else(||row.strip_prefix("enter/esc latest")).unwrap_or(row).trim();
    if text.is_empty(){return true}
    text.strip_prefix('⚠').is_some_and(|s|s.trim().split_once(' ').is_some_and(|(count,label)|
        count.parse::<u32>().is_ok() && matches!(label,"warning · f2 to view"|"warnings · f2 to view")))
}

#[test]
fn codex_wrapped_title_without_usage(){
    let model="gpt-5.4 high · E:\\offline\\project · AWO task awo-test-";
    let expected=parse_footer("codex",&[model.into()]);
    for (tail,ok) in [("output/figur…",true),("output/figur",false),("gpt-other high…",false),
        ("output/figur… · 110% left",false),("output/figur…\r\nConfirm",false)]{
        for level in ["high","low"]{
            let mut p=vt100::Parser::new(12,84,0);
            p.process(format!("› [Pasted Content 1363 chars]\r\n  {}\r\n  {tail}\r\n⚠ 3 warnings · f2 to view",model.replace("high",level)).as_bytes());
            assert_eq!(matches_after_paste("codex",p.screen(),&expected),ok && level=="high");
        }
    }
}

#[test]
fn codex_paste_with_composer_border(){
    let model="gpt-5.4 medium · ~/project";
    let expected=parse_footer("codex",&[model.into()]);
    assert_eq!(expected["model"],"gpt-5.4");
    let rule="─".repeat(84);
    for (border,status,ok) in [
        (rule.as_str(),model,true),
        (rule.as_str(),"gpt-5.4 high · ~/project",false),
        (rule.as_str(),"gpt-other medium · ~/project",false),
        ("── Confirm ──",model,false),
        ("────",model,false),
    ]{
        let mut p=vt100::Parser::new(12,84,0);
        p.process(format!("› [Pasted Content 1049 chars]\r\n{border}\r\n{status}\r\n⚠ 1 warning · f2 to view").as_bytes());
        assert_eq!(matches_after_paste("codex",p.screen(),&expected),ok,"{border} {status}");
    }
}

#[test]
fn codex_collapsed_paste_with_narrow_status(){
    let model="gpt-test（Lab 测试） medium · E:\\example\\";
    let expected=parse_footer("codex",&[model.into()]);
    for (title,hint,ok) in [
        ("history… · 5h 76% left · weekly 89% left","esc latest       ⚠ 5 warnings · f2 to view",true),
        ("history… · 5h 76% left · weekly 89% left","esc latest",true),
        ("history… · 5h 76% left · weekly 89% left","esc latest  unknown",false),
        ("history… · 5h 76% left · weekly 103% left","esc latest",false),
        ("gpt-other high · new","esc latest",false),
    ]{
        for level in ["medium","high"]{
            let mut p=vt100::Parser::new(24,84,0);
            p.process(format!("› [Pasted Content 1813 chars]\r\n  {}\r\n  project\\review · Title\r\n  {title}\r\n  {hint}",model.replace("medium",level)).as_bytes());
            assert_eq!(matches_after_paste("codex",p.screen(),&expected),ok && level=="medium");
        }
    }
}

fn codex_usage_tail(row:&str)->bool {
    let percent=|s:&str| s.strip_suffix("% left")
        .and_then(|n|n.parse::<u8>().ok()).is_some_and(|n|n<=100);
    let Some((head,week))=row.trim().rsplit_once(" · weekly ") else{return false};
    let Some((title,hours))=head.rsplit_once(" · 5h ") else{return false};
    !title.is_empty() && !title.contains('·') && percent(hours) && percent(week)
}

#[test]
fn codex_wrapped_usage_after_paste(){
    let footer="gpt-test（Lab 测试） medium · project · title";
    let expected=parse_footer("codex",&[footer.into()]);
    for (row,ok) in [
        ("continued… · 5h 9% left · weekly 80% left",true),
        ("continued… · 5h 9% left · weekly 101% left",false),
        ("gpt-other high · label · 5h 9% left · weekly 80% left",false),
        ("unrelated",false),
    ]{
        for level in ["medium","low"]{
            let mut p=vt100::Parser::new(36,180,0);
            p.process(format!("› draft\r\n{}\r\n{row}\r\n⚠ 5 warnings · f2 to view",footer.replace("medium",level)).as_bytes());
            assert_eq!(matches_after_paste("codex",p.screen(),&expected),ok && level=="medium");
        }
    }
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
