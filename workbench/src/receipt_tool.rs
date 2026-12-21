use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::io::{BufRead, Write, Read};

pub fn serve() -> Result<()> {
    let state=std::env::var("MAID_REPLY_STATE").context("Missing host location")?;
    let token=std::env::var("MAID_REPLY_TOKEN").context("Missing window credential")?;
    protocol(std::io::stdin().lock(),std::io::stdout().lock(),
        |request|crate::host::bridge::submit(&state,&token,request),
        |task,msg|crate::host::Host::negotiated_existing(std::path::Path::new(&state))?.reply(task,msg,&token))
}

pub(crate) fn protocol(mut input:impl BufRead,mut output:impl Write,
    mut submit:impl FnMut(Value)->Result<Value>,reply:impl Fn(&str,&str)->Result<()>) -> Result<()> {
    loop {
        let mut line=String::new();
        if input.by_ref().take(65537).read_line(&mut line)?==0 {break}
        ensure!(line.len()<=65536,"Request too large");
        let req:Value=serde_json::from_str(&line)?;
        let Some(id)=req.get("id") else {continue};
        let result=match req["method"].as_str(){
          Some("initialize")=>json!({"instructions":"For project deliverables call window_context before editing. Apply enabled skills within the user request and project rules. Recheck after project or role changes.","protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"maid-receipts","version":"1"}}),
          Some("ping")=>json!({}),
          Some("tools/list")=>json!({"tools":[{"name":"window_context","annotations":{"readOnlyHint":true,"openWorldHint":false},"description":"Read this MAID window's project, role, task, handoff and available capabilities.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}},
            {"name":"secretary_note","description":"Secretary only. Save or replace secretary-<name>.md in the dedicated secretary folder.","inputSchema":{"type":"object","properties":{"name":{"type":"string"},"text":{"type":"string"}},"required":["name","text"],"additionalProperties":false}},
            {"name":"workspace_status","description":"Secretary only. Read window status and counts. Set progress for task, handoff, recent delivery IDs, message blockers and recent_alerts for this launch. Finished means stable idle after work, not task acceptance.","inputSchema":{"type":"object","properties":{"progress":{"type":"boolean"}},"additionalProperties":false}},
            {"name":"set_role","description":"Initialize only this window's role when the user names it. Same name is safe to retry. Cannot overwrite or grant permissions. For an existing role use Alt+E.","annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{"role":{"type":"string","minLength":1,"maxLength":256}},"required":["role"],"additionalProperties":false}},
            {"name":"contacts","annotations":{"readOnlyHint":true,"openWorldHint":false},"description":"List permitted message recipients. The designated secretary connects across projects.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}},
            {"name":"message","description":"Send an authorized ordinary message. Use the exact contact identity and reuse the key for retries.","inputSchema":{"type":"object","properties":{"key":{"type":"string"},"to":{"type":"object"},"body":{"type":"string"}},"required":["key","to","body"],"additionalProperties":false}},
            {"name":"lookup","description":"Check an outgoing delivery by its original key.","inputSchema":{"type":"object","properties":{"key":{"type":"string"}},"required":["key"],"additionalProperties":false}},
            {"name":"reply","description":"Record a completion summary for the MAID task delivered to this window.","inputSchema":{"type":"object","properties":{"task_id":{"type":"string"},"summary":{"type":"string"}},"required":["task_id","summary"],"additionalProperties":false}},
            {"name":"awo_report","description":"Submit a structured AWO report for the delivery assigned to this window.",
             "inputSchema":{"type":"object","properties":{"delivery":{"type":"string"},"summary":{"type":"string"},
                "paths":{"type":"array","items":{"type":"string"}},"checks":{"type":"string"},
                "issues":{"type":"array","items":{"type":"string"}}},
                "required":["delivery","summary","paths","checks","issues"],"additionalProperties":false}}]}),
          Some("tools/call") if matches!(req["params"]["name"].as_str(),Some("window_context"|"set_role"|"secretary_note"|"workspace_status"|"contacts"|"message"|"lookup"))=>{
            let mut request=req["params"]["arguments"].clone();
            if !request.is_object(){request=json!({});}
            request["op"]=req["params"]["name"].clone();
            let result=submit(request);
            let failed=result.is_err();
            let text=match result{Ok(value)=>value.to_string(),Err(error)=>error.to_string()};
            json!({"content":[{"type":"text","text":text}],"isError":failed})
          }
          Some("tools/call") if req["params"]["name"]=="awo_report"=>{
            let a=&req["params"]["arguments"];
            let report=json!({"summary":a["summary"],"paths":a["paths"],"checks":a["checks"],"issues":a["issues"]});
            let request=json!({"op":"report","delivery":a["delivery"],"report":report});
            let result=submit(request);
            let failed=result.is_err();
            let text=match result{Ok(value)=>value.to_string(),Err(error)=>error.to_string()};
            json!({"content":[{"type":"text","text":text}],"isError":failed})
          }
          Some("tools/call") if req["params"]["name"]=="reply" =>{
            let args=&req["params"]["arguments"];
            let receipt=(|| -> Result<()> {
                let task=args["task_id"].as_str().context("Missing task ID")?;
                let msg=args["summary"].as_str().context("Missing summary")?;
                reply(task,msg)
            })();
            let(ok,text)=match receipt {Ok(())=>(true,"Reply recorded.".to_owned()),Err(e)=>(false,e.to_string())};
            json!({"content":[{"type":"text","text":text}],"isError":!ok})
          }
          _=>{writeln!(output,"{}",json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}}))?;output.flush()?;continue}
        };
        writeln!(output,"{}",json!({"jsonrpc":"2.0","id":id,"result":result}))?;output.flush()?;
    }
    Ok(())
}
