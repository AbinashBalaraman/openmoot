// Bounded static local image header check shared by explicit local previews.
export function boundedDraftImage(bytes,type,maxSide=2048){
  const n=bytes.length,u16=i=>bytes[i]*256+bytes[i+1],u32=i=>u16(i)*65536+u16(i+2);
  const dimensions=(w,h)=>w>0&&h>0&&w<=maxSide&&h<=maxSide;
  if(type==='image/png'){
    if(n<33||![137,80,78,71,13,10,26,10].every((b,i)=>bytes[i]===b)||u32(8)!==13||
      String.fromCharCode(...bytes.subarray(12,16))!=='IHDR'||!dimensions(u32(16),u32(20)))return false;
    // Do not preview animation. A normal file remains sendable regardless.
    for(let i=8;i+12<=n;){
      const size=u32(i),end=i+12+size;
      if(end>n||String.fromCharCode(...bytes.subarray(i+4,i+8))==='acTL')return false;
      if(String.fromCharCode(...bytes.subarray(i+4,i+8))==='IEND')return size===0&&end===n;
      i=end;
    }
    return false;
  }
  if(type!=='image/jpeg'||n<4||bytes[0]!==255||bytes[1]!==216)return false;
  // Baseline or progressive JPEG frame, before the first image scan.
  for(let i=2;i<n;){
    if(bytes[i++]!==255)return false;
    while(i<n&&bytes[i]===255)i++;
    const marker=bytes[i++];
    if(i+2>n||marker===218||marker===217)return false;
    const length=u16(i);if(length<2||i+length>n)return false;
    if(marker===192||marker===194)return length>=8&&dimensions(u16(i+5),u16(i+3));
    i+=length;
  }
  return false;
}
