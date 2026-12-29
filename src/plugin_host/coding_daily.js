// Runs inside the reviewed Coding Daily 1.4.2 page's closure. Generate only
// the selected period from the daily grant, never from sessions or files.
async function readBundle() { return null }
async function ensure(day, id, force, turn) {
  const r = range(day, span, today())
  const totals = await bridge.read("usage:day", {date:r.to, from:r.from})
  if (seq !== turn) return
  for (const d of totals.days) {
    const key = "day/"+d.date+"/"+d.date
    if (!reports.has(key)) reports.set(key, {partial:true,gateway:{calls:d.calls,input:d.input,output:d.output}})
  }
  const counts = new Map(), providers = new Set()
  let partial = totals.moreAgents > 0
  for (const agent of totals.agents) {
    partial ||= agent.moreModels > 0
    for (const m of agent.models) {
      providers.add(m.provider)
      counts.set(m.model,(counts.get(m.model)||0)+m.calls)
    }
  }
  reports.set(id, {
    ...r,date:r.to,generated:Date.now(),
    warnings:["离线网关汇总。未读取项目、会话、工具、小时明细或脱敏记录，相关指标不可用。"],
    gateway:{
      calls:totals.calls, failed:totals.errors, input:totals.input, output:totals.output,
      cache:totals.cacheRead+totals.cacheWrite, modelCount:partial?"—":counts.size,
      model:partial?"":Array.from(counts).sort((a,b)=>b[1]-a[1])[0]?.[0],
      providers:partial?"—":providers.size, cancel:"—", recovered:"—", errorCount:null
    }
  })
}
