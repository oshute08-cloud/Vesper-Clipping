// Stands in for FFmpeg on a PC with an AMD card: checks AMD's options, notes
// them and lets NVIDIA's encoder do the work.
use std::{env,fs::OpenOptions,io::Write,process::{Command,exit}};
fn main(){
    let me=env::current_exe().unwrap(); let real=me.with_file_name("ffmpeg-real.exe");
    let a:Vec<String>=env::args().skip(1).collect(); let mode=env::var("STAND").unwrap_or_default();
    let amd=a.iter().any(|x|x.ends_with("_amf")||x.contains("sr_amf"));
    let trial=a.iter().any(|x|x=="lavfi")&&a.last().is_some_and(|x|x=="-");
    let nv=a.iter().any(|x|x.ends_with("_nvenc"));
    if amd||nv||a.iter().any(|x|x.ends_with("_mf")) { if let Ok(l)=env::var("STAND_LOG"){ let mut f=OpenOptions::new().create(true).append(true).open(l).unwrap(); let _=writeln!(f,"{}{}",if trial{"TRIAL "}else{""},a.join(" ")); } }
    if amd && (mode=="none" || mode=="late"&&!trial) { eprintln!("stand: no"); exit(1); }
    if mode=="old" && a.iter().any(|x|x=="av1_amf"||x=="main10"||x.contains("sr1-1")) { exit(1); }
    let mut o:Vec<String>=vec![]; let mut i=0; let mut kind="";
    while i<a.len(){ let x=a[i].as_str(); let v=a.get(i+1).cloned().unwrap_or_default();
        if x.ends_with("_amf"){ kind=if x.starts_with("h264"){"h264"}else if x.starts_with("hevc"){"hevc"}else{"av1"}; o.push(format!("{kind}_nvenc")); i+=1; continue; }
        if kind!="" && ["-usage","-quality","-qp_i","-qp_b"].contains(&x) { if kind=="hevc"&&x=="-qp_b"{exit(9)} i+=2; continue; }
        if kind!="" && x=="-qp_p" { let q:f64=v.parse().unwrap(); if q>51.&&kind!="av1"{exit(9)} o.push("-qp".into()); o.push(v); i+=2; continue; }
        if kind!="" && x=="-rc" { o.push(x.into()); o.push(match v.as_str(){"cqp"=>"constqp","vbr_peak"=>"vbr",_=>exit(9)}.into()); i+=2; continue; }
        if kind!="" && x=="-forced_idr" { o.push("-forced-idr".into()); o.push(v); i+=2; continue; }
        if x.contains("sr_amf=") { let mut t=x.to_string(); while let Some(p)=t.find("sr_amf="){ let e=p+t[p..].find(",hwdownload").expect("hwdownload"); let part=t[p+7..e].to_string(); let size=part.split(":algorithm").next().unwrap().to_string(); t=format!("{}scale={}:flags=lanczos{}",&t[..p],size,&t[e+11..]); } o.push(t); i+=1; continue; }
        o.push(a[i].clone()); i+=1; }
    exit(Command::new(real).args(o).status().unwrap().code().unwrap_or(1));
}
