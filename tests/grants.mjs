import assert from "node:assert/strict";
import { readFileSync, statSync } from "node:fs";

export function manager(viewer) {
  const {origin,hash} = new URL(viewer);
  const key = hash.split(":")[1];
  async function request(method, path="", body, auth=key) {
    return fetch(origin+"/access"+path, {
      method, headers: {authorization:"Bearer "+auth, "content-type":"application/json"},
      body:body && JSON.stringify(body)
    });
  }
  return {
    request,
    async create(name, scope={mode:"org"}) {
      const response = await request("POST","",{name,scope});
      assert.equal(response.status,200);
      const grant = (await response.json()).at(-1);
      assert.deepEqual(grant.scope,scope);
      assert.equal(statSync(grant.path).mode & 0o077,0);
      const raw = readFileSync(grant.path,"utf8");
      assert.ok(!raw.includes(key));
      assert.equal(JSON.parse(raw).viewer,undefined);
      return grant;
    },
    async revoke(grant) {
      const response = await request("DELETE","/"+grant.id);
      assert.equal(response.status,200);
      assert.equal((await response.json()).some(g=>g.id===grant.id),false);
      assert.equal(statSync(grant.path).size,0);
    }
  };
}
