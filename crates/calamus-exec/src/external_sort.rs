//! Bounded run generation and pairwise external merge sorting.
//! Scratch files are private to one execution and removed on normal unwind.
use crate::{MemoryBudget,RelError};
use calamus_schema::Scalar;
use std::{cmp::Ordering,fs::{self,File,OpenOptions},io::{self,BufReader,BufWriter,Read,Write},path::{Path,PathBuf},sync::atomic::{AtomicU64,Ordering as AtomicOrdering}};
type Row=Vec<Scalar>;
#[derive(Clone,Copy,Debug)]
pub struct SortKey{pub column:usize,pub descending:bool}
#[derive(Debug)]
pub enum SortError{Relational(RelError),Io(io::Error),Corrupt}
impl From<io::Error> for SortError{fn from(e:io::Error)->Self{Self::Io(e)}}
impl From<RelError> for SortError{fn from(e:RelError)->Self{Self::Relational(e)}}
static NEXT:AtomicU64=AtomicU64::new(0);
struct Scratch(PathBuf);
impl Drop for Scratch{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
fn compare(a:&Row,b:&Row,keys:&[SortKey])->Ordering{
    for k in keys{let c=a[k.column].cmp(&b[k.column]);let c=if k.descending{c.reverse()}else{c};if !c.is_eq(){return c}}a.cmp(b)
}
fn row_size(row:&Row)->usize{row.iter().fold(std::mem::size_of::<Row>(),|n,v|n.saturating_add(v.memory_bytes()))}
fn write_row(writer:&mut impl Write,row:&Row)->Result<(),SortError>{
    let mut encoded=Vec::new();encoded.extend(u32::try_from(row.len()).map_err(|_|RelError::Budget)?.to_le_bytes());
    for v in row{v.encode(&mut encoded)}
    writer.write_all(&u32::try_from(encoded.len()).map_err(|_|RelError::Budget)?.to_le_bytes())?;writer.write_all(&encoded)?;Ok(())
}
fn read_row(reader:&mut impl Read,max:usize,keys:&[SortKey])->Result<Option<Row>,SortError>{
    let mut len=[0;4];if reader.read(&mut len[..1])?==0{return Ok(None)}reader.read_exact(&mut len[1..])?;
    let len=u32::from_le_bytes(len) as usize;if len<4||len>max{return Err(SortError::Corrupt)}
    let mut bytes=vec![0;len];reader.read_exact(&mut bytes)?;
    let count=u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
    if count>(len-4).min(max/std::mem::size_of::<Scalar>()){return Err(SortError::Corrupt)}
    let mut tail=&bytes[4..];let mut row=Vec::with_capacity(count);
    for _ in 0..count{row.push(Scalar::decode_prefix(&mut tail).ok_or(SortError::Corrupt)?);}
    if !tail.is_empty()||row_size(&row)>max||keys.iter().any(|k|k.column>=row.len()){return Err(SortError::Corrupt)}Ok(Some(row))
}
fn writer(path:&Path)->Result<BufWriter<File>,SortError>{Ok(BufWriter::with_capacity(1024,OpenOptions::new().write(true).create_new(true).open(path)?))}
fn reader(path:&Path)->Result<BufReader<File>,SortError>{Ok(BufReader::with_capacity(1024,File::open(path)?))}
/// Sort streamed scalar rows using temporary runs. The row budget bounds
/// total input, and byte budget bounds accounted row payloads and run buffers;
/// allocation overhead and OS caches are outside the contract.
pub fn external_sort(rows:impl IntoIterator<Item=Row>,keys:&[SortKey],scratch_parent:&Path,budget:MemoryBudget,mut visit:impl FnMut(Row)->Result<bool,SortError>)->Result<(),SortError>{
    if budget.bytes<16384||budget.rows==0{return Err(RelError::Budget.into())}
    let max=budget.bytes/8;let run_limit=budget.bytes/2;
    let path=scratch_parent.join(format!(".calamus-sort-{}-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos(),NEXT.fetch_add(1,AtomicOrdering::Relaxed)));
    fs::create_dir(&path)?;let scratch=Scratch(path);let mut sequence=0usize;
    let mut runs=Vec::new();let mut batch=Vec::new();let mut bytes=0usize;
    let flush=|batch:&mut Vec<Row>,sequence:&mut usize,runs:&mut Vec<PathBuf>|->Result<(),SortError>{
        if batch.is_empty(){return Ok(())}batch.sort_by(|a,b|compare(a,b,keys));
        let path=scratch.0.join(sequence.to_string());*sequence+=1;
        let mut out=writer(&path)?;for row in batch.drain(..){write_row(&mut out,&row)?;}out.flush()?;runs.push(path);Ok(())
    };
    for (n,row) in rows.into_iter().enumerate(){
        if n>=budget.rows||row_size(&row)>max/2{return Err(RelError::Budget.into())}
        if keys.iter().any(|k|k.column>=row.len()){return Err(RelError::InvalidColumn.into())}
        let size=row_size(&row);if bytes.saturating_add(size)>run_limit{flush(&mut batch,&mut sequence,&mut runs)?;bytes=0;}
        bytes=bytes.saturating_add(size);batch.push(row);
    }
    flush(&mut batch,&mut sequence,&mut runs)?;
    while runs.len()>1{
        let mut next=Vec::new();let mut runs_iter=runs.into_iter();
        while let Some(a)=runs_iter.next(){
            let Some(b)=runs_iter.next() else{next.push(a);break};
            let path=scratch.0.join(sequence.to_string());sequence+=1;
            let(mut x,mut y)=(reader(&a)?,reader(&b)?);let mut out=writer(&path)?;
            let(mut p,mut q)=(read_row(&mut x,max,keys)?,read_row(&mut y,max,keys)?);
            loop{match (&p,&q){
                (None,None)=>break,
                (Some(a),Some(b)) if compare(a,b,keys).is_gt()=>{write_row(&mut out,b)?;q=read_row(&mut y,max,keys)?;}
                (Some(a),_)=>{write_row(&mut out,a)?;p=read_row(&mut x,max,keys)?;}
                (None,Some(b))=>{write_row(&mut out,b)?;q=read_row(&mut y,max,keys)?;}
            }}
            out.flush()?;drop(out);drop(x);drop(y);fs::remove_file(a)?;fs::remove_file(b)?;next.push(path);
        }
        runs=next;
    }
    if let Some(path)=runs.pop(){let mut input=reader(&path)?;while let Some(row)=read_row(&mut input,max,keys)?{if !visit(row)?{break}}}
    Ok(())
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn multi_run_sort_matches_memory_order(){
        let rows:Vec<_>=(0..1000).rev().map(|i|vec![Scalar::I64(i%19),Scalar::String(format!("{i:05}"))]).collect();
        let keys=[SortKey{column:0,descending:true},SortKey{column:1,descending:false}];
        let mut expected=rows.clone();expected.sort_by(|a,b|compare(a,b,&keys));let mut actual=Vec::new();
        external_sort(rows,&keys,&std::env::temp_dir(),MemoryBudget{bytes:32768,rows:1000},|r|{actual.push(r);Ok(true)}).unwrap();assert_eq!(actual,expected);
    }
}
