import json, os, urllib.request, urllib.error, http.cookiejar, sys
BASE='http://127.0.0.1:8090/api/v1'

def required(name):
    value = os.environ.get(name)
    if not value:
        raise SystemExit(f'missing required test secret: {name}')
    return value

def session(e,pw):
    jar=http.cookiejar.CookieJar(); op=urllib.request.build_opener(urllib.request.HTTPCookieProcessor(jar))
    d=json.dumps({'email':e,'password':pw}).encode()
    r=urllib.request.Request(BASE+'/auth/login',data=d,method='POST'); r.add_header('Content-Type','application/json')
    with op.open(r,timeout=20) as x: tok=json.loads(x.read().decode())['csrf_token']
    def c(m,p,b=None):
        dd=json.dumps(b).encode() if b is not None else None
        rq=urllib.request.Request(BASE+p,data=dd,method=m); rq.add_header('Content-Type','application/json'); rq.add_header('x-csrf-token',tok)
        try:
            with op.open(rq,timeout=120) as x: raw=x.read().decode(); return x.status, (json.loads(raw) if raw.strip() else None)
        except urllib.error.HTTPError as e:
            raw=e.read().decode()
            try: return e.code, json.loads(raw) if raw.strip() else None
            except Exception: return e.code, raw[:300]
    return c
TEST_EMAIL = required('VPS_TEST_EMAIL')
TEST_PASSWORD = required('VPS_TEST_PASSWORD')
TEST_VM_NAME = required('VPS_TEST_VM_NAME')
c=session(TEST_EMAIL, TEST_PASSWORD)
st,v=c('GET','/vms'); vm=[x for x in v['vms'] if x['name']==TEST_VM_NAME][0]; vid=vm['id']

def show(label, res):
    st,body = res
    summary = body if not isinstance(body, dict) else {k:(v if k!='password' else '<redacted>') for k,v in body.items() if k in ('error','ok','applied','detail','current','hostname','nameservers','password')}
    print(f'{label:24s} {st} {json.dumps(summary)[:220]}')
    return body

print('=== credentials ===')
show('meta', c('GET',f'/vms/{vid}/credentials'))
show('reveal (none yet)', c('GET',f'/vms/{vid}/credentials/reveal'))
st,rot=c('POST',f'/vms/{vid}/credentials/rotate',{})
show('rotate+verify', (st,rot))
newpw = rot.get('password') if isinstance(rot,dict) else None
show('reveal after', c('GET',f'/vms/{vid}/credentials/reveal'))
if newpw: print('generated credential verified (not persisted)')

print('\n=== hostname (OS level) ===')
show('read', c('GET',f'/vms/{vid}/os-hostname'))
orig = None
st,h = c('GET',f'/vms/{vid}/os-hostname')
if isinstance(h,dict) and isinstance(h.get('current'),dict): orig = h['current'].get('hostname')
print('original hostname:', orig)
show('invalid', c('PUT',f'/vms/{vid}/os-hostname',{'hostname':'bad_host!'}))
if orig:
    tmp = 'astyrz-test-01'
    show('set temp', c('PUT',f'/vms/{vid}/os-hostname',{'hostname':tmp}))
    show('readback', c('GET',f'/vms/{vid}/os-hostname'))
    show('restore', c('PUT',f'/vms/{vid}/os-hostname',{'hostname':orig}))

print('\n=== dns ===')
show('read', c('GET',f'/vms/{vid}/dns'))
show('bad ns', c('PUT',f'/vms/{vid}/dns',{'nameservers':['dns.google']}))
show('too many', c('PUT',f'/vms/{vid}/dns',{'nameservers':['1.1.1.1','8.8.8.8','9.9.9.9','1.0.0.1','8.8.4.4']}))
show('set', c('PUT',f'/vms/{vid}/dns',{'nameservers':['1.1.1.1','8.8.8.8'],'search_domain':None}))

print('\n=== firewall ===')
st,fw = c('GET',f'/vms/{vid}/firewall'); print('read ->', st, 'options_error:', (fw or {}).get('options_error'))
show('bad proto', c('POST',f'/vms/{vid}/firewall/rules',{'direction':'in','action':'ACCEPT','proto':'sctp'}))
show('bad cidr', c('POST',f'/vms/{vid}/firewall/rules',{'direction':'in','action':'ACCEPT','proto':'tcp','source':'not-a-cidr'}))
st,rule=c('POST',f'/vms/{vid}/firewall/rules',{'direction':'in','action':'ACCEPT','proto':'tcp','dport':'22','comment':'ssh test'})
show('add rule', (st,rule))
if st==201 and isinstance(rule,dict):
    show('delete rule', c('DELETE',f'/vms/{vid}/firewall/rules/{rule["rule"]["id"]}'))

print('\n=== iso / rescue ===')
show('isos', c('GET',f'/vms/{vid}/isos'))
show('mount unapproved', c('POST',f'/vms/{vid}/iso/mount',{'volid':'local:iso/nope.iso'}))
show('rescue state', c('GET',f'/vms/{vid}/rescue'))
show('rescue enable', c('POST',f'/vms/{vid}/rescue/enable',{}))

print('\n=== schedules ===')
show('bad kind', c('POST',f'/vms/{vid}/schedules',{'kind':'explode','time_of_day':'03:00'}))
show('bad time', c('POST',f'/vms/{vid}/schedules',{'kind':'reboot','time_of_day':'25:99'}))
st,sch=c('POST',f'/vms/{vid}/schedules',{'kind':'reboot','time_of_day':'03:30','weekday':1,'timezone':'Asia/Kolkata'})
show('create', (st,sch))
if st==201:
    sid=sch['schedule']['id']
    show('toggle off', c('PUT',f'/vms/{vid}/schedules/{sid}',{'enabled':False}))
    show('list', c('GET',f'/vms/{vid}/schedules'))
    show('delete', c('DELETE',f'/vms/{vid}/schedules/{sid}'))

print('\n=== cancellation request ===')
st,cr=c('POST',f'/vms/{vid}/cancel-request',{'reason':'test'})
show('request', (st,cr))
