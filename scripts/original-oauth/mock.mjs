// Bun preload. Mock the desktop boundaries through upstream's own test
// factories, keeping the package tree, Rust worker and provider code intact.
import { mock } from "bun:test"
import { appendFileSync, existsSync, writeFileSync } from "node:fs"
import { join, dirname } from "node:path"

const entry = process.argv[2]
const fixture = import.meta.dir
const reply = data => Response.json({ code: 0, data })
globalThis.fetch = async (input, init) => {
  const r = new Request(input, init)
  const path = new URL(r.url).pathname
  if (path.endsWith("/auth/state")) return reply({ state:"local", authUrl:"https://localhost/login" })
  if (path.endsWith("/auth/token")) return reply({accessToken:"demo-first", refreshToken:"demo-renew", expiresIn:3600})
  if (path.endsWith("/login/account")) return reply({uid:"demo"})
  if (path.endsWith("/token/refresh")) {
    const denied = existsSync(join(fixture,"reject"))
    appendFileSync(join(fixture,"renewals"), denied ? "refused\n" : "renewed\n")
    if (denied) return Response.json({code:12153,message:"invalid_grant: revoked"},{status:401})
    return reply({accessToken:"demo-next",refreshToken:"demo-second",expiresIn:3600})
  }
  if (path.endsWith("/models")) return Response.json({data:[{id:"k3-agent",display_name:"K3",context_length:1000000}]})
  if (!path.endsWith("/chat/completions")) return new Response("",{status:503})
  const body = r.headers.get("content-encoding") === "gzip" ? JSON.parse(new TextDecoder().decode(Bun.gunzipSync(new Uint8Array(await r.arrayBuffer())))) : await r.json()
  const choice = {index:0,finish_reason:"stop"}
  const message = {role:"assistant",content:"pong"}
  const chunk = {id:"demo",model:body.model,created:1}
  if (body.stream) {
    const frame = {...chunk,object:"chat.completion.chunk",choices:[{...choice,delta:message}]}
    return new Response("data: "+JSON.stringify(frame)+"\n\ndata: [DONE]\n\n",{headers:{"content-type":"text/event-stream"}})
  }
  return Response.json({...chunk,object:"chat.completion",choices:[{...choice,message}]})
}
if (entry?.endsWith(".mjs")) {
  const pkg = await import(join(dirname(entry),"index.mjs"))
  if (pkg._internal?.DoubaoError) {
    const signedIn = join(fixture, "doubao-ready")
    mock.module(entry,()=>({default:async()=>pkg._internal.createPlugin({
      pick:()=>({app:{name:"fixture"},binary:"fixture"}),
      doubao:{
        waitSignedIn:async()=>{writeFileSync(signedIn,"ready");return {name:"local"}},
        async ask(){
          if (!existsSync(signedIn)) await Bun.sleep(15000)
          return {text:"pong"}
        }
      }
    })}))
  } else if (pkg._internal?.readDesktop) {
    mock.module(entry,()=>({default:async()=>pkg._internal.createPlugin({
      readSession:()=>({uid:"demo01",workToken:"synthetic",deviceId:"fixture",webToken:""}),
      fetchImpl:globalThis.fetch
    })}))
  }
}
