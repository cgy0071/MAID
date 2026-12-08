use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::io::{BufRead, Write, Read};

pub fn serve() -> Result<()> {
    let state=std::env::var("MAID_REPLY_STATE").context("Missing host location")?;
    let token=std::env::var("MAID_REPLY_TOKEN").context("Missing window credential")?;
    let stdin=std::io::stdin(); let mut input=stdin.lock();
    let stdout=std::io::stdout(); let mut output=stdout.lock();
    loop {
        let mut line=String::new();
        if input.by_ref().take(65537).read_line(&mut line)?==0 {break}
        ensure!(line.len()<=65536,"Request too large");
        let req:Value=serde_json::from_str(&line)?;
        let Some(id)=req.get("id") else {continue};
        let result=match req["method"].as_str(){
          Some("initialize")=>json!({"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"maid-receipts","version":"1"}}),
          Some("ping")=>json!({}),
          Some("tools/list")=>json!({"tools":[{"name":"reply","description":"Record a completion summary for the MAID task delivered to this window.","inputSchema":{"type":"object","properties":{"task_id":{"type":"string"},"summary":{"type":"string"}},"required":["task_id","summary"],"additionalProperties":false}}]}),
          Some("tools/call") if req["params"]["name"]=="reply" =>{
            let args=&req["params"]["arguments"];
            let receipt=(|| -> Result<()> {
                let task=args["task_id"].as_str().context("Missing task ID")?;
                let msg=args["summary"].as_str().context("Missing summary")?;
                crate::host::Host::negotiated_existing(std::path::Path::new(&state))?.reply(task,msg,&token)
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
