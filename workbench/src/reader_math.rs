use super::*;

fn width(s:&str)->usize{Span::raw(s).width()}
fn centered(s:&str,n:usize)->String{
    let pad=n.saturating_sub(width(s));
    format!("{}{}{}"," ".repeat(pad/2),s," ".repeat(pad-pad/2))
}

#[derive(Default)]
struct Atom { top:String, mid:String, bottom:String }

fn script(value:&str,upper:bool)->String{
    let (keys,map)=if upper{
        ("0123456789+-=()abcdefghijklmnoprstuvwxyz","⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ᵃᵇᶜᵈᵉᶠᵍʰⁱʲᵏˡᵐⁿᵒᵖʳˢᵗᵘᵛʷˣʸᶻ")
    }else{
        ("0123456789+-=()aehijklmnoprstuvx","₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎ₐₑₕᵢⱼₖₗₘₙₒₚᵣₛₜᵤᵥₓ")
    };
    value.chars().map(|c|map.chars().nth(keys.find(c)?)).collect::<Option<String>>()
        .unwrap_or_else(||format!("{}({value})",if upper{"^"}else{"_"}))
}

fn take(s:&mut &str)->Option<char>{
    let c=s.chars().next()?;
    *s=&s[c.len_utf8()..];
    Some(c)
}
fn arg(s:&mut &str,depth:u8)->Option<String>{
    *s=s.trim_start();
    if depth>16{return None}
    if !s.starts_with('{'){return Some(atom(s,false,depth+1)?.mid)}
    take(s)?;
    let mut out=String::new();
    while !s.starts_with('}'){out.push_str(&atom(s,false,depth+1)?.mid)}
    take(s)?;
    Some(out)
}
fn atom(s:&mut &str,block:bool,depth:u8)->Option<Atom>{
    let mut a=Atom::default();
    let c=take(s)?;
    match c{
        '{'=>{let mut level=1;let mut raw=String::new();
            while level>0{let ch=take(s)?;match ch{'{'=>level+=1,'}'=>level-=1,_=>{}}
                if level>0{raw.push(ch)}
            }
            if depth>=16{return None}
            let mut sub=raw.as_str();
            while !sub.is_empty(){a.mid.push_str(&atom(&mut sub,false,depth+1)?.mid)}
        }
        '^'|'_'=>{
            let value=arg(s,depth)?;
            if block{
                if c=='^'{a.top=value}else{a.bottom=value}
            }else{a.mid=script(&value,c=='^')}
        }
        '\\'=>{
            let n=s.bytes().take_while(u8::is_ascii_alphabetic).count();
            let cmd=&s[..n];*s=&s[n..];
            if n==0{
                let ch=take(s)?;
                a.mid=match ch{'!'=>String::new(),','|';'|':'|' '=>" ".into(),_=>ch.to_string()};
            }else if matches!(cmd,"frac"|"tfrac"|"dfrac"){
                let numer=arg(s,depth)?;
                let denom=arg(s,depth)?;
                if block{
                    a.mid="─".repeat(width(&numer).max(width(&denom))+2);
                    a.top=numer;a.bottom=denom;
                }else{a.mid=format!("({numer})/({denom})")}
            }else if matches!(cmd,"mathrm"|"mathbf"|"text"|"operatorname"|"mathit"|"mathcal"|"sqrt"|"tag"|"begin"|"end"){
                let val=arg(s,depth)?;
                a.mid=match cmd{
                    "sqrt"=>format!("√({val})"),"tag"=>format!("   ({val})"),
                    "begin"|"end" if matches!(val.as_str(),"aligned"|"equation"|"align"|"cases")=>String::new(),
                    "begin"|"end"=>format!("\\{cmd}{{{val}}}"),_=>val
                };
            }else{
                a.mid=match cmd{
                    "alpha"=>"α","beta"=>"β","gamma"=>"γ","delta"=>"δ","Delta"=>"Δ","epsilon"=>"ε",
                    "theta"=>"θ","pi"=>"π","mu"=>"μ","lambda"=>"λ","sigma"=>"σ","omega"=>"ω",
                    "infty"=>"∞","times"=>"×","cdot"=>"·","pm"=>"±","le"|"leq"=>"≤","ge"|"geq"=>"≥",
                    "neq"=>"≠","approx"=>"≈","to"|"rightarrow"=>"→","sum"=>"∑","prod"=>"∏","int"=>"∫",
                    "partial"=>"∂","nabla"=>"∇","in"=>"∈","forall"=>"∀","exists"=>"∃",
                    "varphi"=>"φ","phi"=>"ϕ","ell"=>"ℓ","rho"=>"ρ","tau"=>"τ","eta"=>"η","xi"=>"ξ",
                    "Gamma"=>"Γ","Omega"=>"Ω","Sigma"=>"Σ","dots"|"ldots"=>"…","cdots"=>"⋯",
                    "left"|"right"|"limits"=>"","quad"=>"  ","qquad"=>"    ","max"|"min"|"sin"|"cos"|"log"|"exp"=>cmd,
                    _=>{a.mid=format!("\\{cmd}");while s.starts_with('{'){a.mid.push_str(&format!("{{{}}}",arg(s,depth)?))}return Some(a)}
                }.into()
            }
        }
        _=>a.mid=c.to_string(),
    }
    Some(a)
}

pub(super) fn linear(mut s:&str)->String{
    let mut out=String::new();
    while !s.is_empty(){
        let before=s;
        if let Some(a)=atom(&mut s,false,0){out.push_str(&a.mid)}
        else{out.push_str(before);break}
    }
    out
}

pub(super) fn display(mut s:&str,cols:usize)->Option<Vec<String>>{
    if s.len()>8192{return None}
    let mut lines=vec![];
    let mut row=[String::new(),String::new(),String::new()];
    let mut used=0;
    let flush=|lines:&mut Vec<String>,row:&mut [String;3]|{
        for (i,r) in row.iter_mut().enumerate(){
            if i==1 || !r.trim().is_empty(){lines.push(r.trim_end().to_string())}
            r.clear();
        }
    };
    while !s.is_empty(){
        let mut a=atom(&mut s,true,0)?;
        if a.mid.is_empty() && s.starts_with(if a.top.is_empty(){'^'}else{'_'}) && (!a.top.is_empty() || !a.bottom.is_empty()){
            let b=atom(&mut s,true,0)?;
            a.top+=&b.top;a.bottom+=&b.bottom;
        }
        let n=width(&a.mid).max(width(&a.top)).max(width(&a.bottom));
        if n>cols{return None}
        if used+n>cols{flush(&mut lines,&mut row);used=0}
        for (r,part) in row.iter_mut().zip([a.top,a.mid,a.bottom]){r.push_str(&centered(&part,n))}
        used+=n;
    }
    flush(&mut lines,&mut row);
    Some(lines)
}
