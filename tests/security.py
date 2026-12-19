import json, os, urllib.request, urllib.error, http.cookiejar
BASE='http://127.0.0.1:8090/api/v1'

def required(name):
    value = os.environ.get(name)
    if not value:
        raise SystemExit(f'missing required test secret: {name}')
    return value

EMAIL_A = required('SECURITY_USER_A_EMAIL')
PW_A = required('SECURITY_USER_A_PASSWORD')
EMAIL_R = required('SECURITY_USER_R_EMAIL')
PW_R = required('SECURITY_USER_R_PASSWORD')

def session(email, pw):
    jar=http.cookiejar.CookieJar(); op=urllib.request.build_opener(urllib.request.HTTPCookieProcessor(jar))
    d=json.dumps({'email':email,'password':pw}).encode()
    r=urllib.request.Request(BASE+'/auth/login',data=d,method='POST'); r.add_header('Content-Type','application/json')
    with op.open(r,timeout=20) as x: body=json.loads(x.read().decode())
    def call(m,p,b=None,csrf=True):
        dd=json.dumps(b).encode() if b is not None else None
        rq=urllib.request.Request(BASE+p,data=dd,method=m); rq.add_header('Content-Type','application/json')
        if csrf: rq.add_header('x-csrf-token', body['csrf_token'])
        try:
            with op.open(rq,timeout=25) as x: return x.status, x.read().decode()
        except urllib.error.HTTPError as e: return e.code, e.read().decode()
    return call

A = session(EMAIL_A, PW_A)
R = session(EMAIL_R, PW_R)
st,b = A('GET','/vms'); pvm=json.loads(b)['vms'][0]
st,b = R('GET','/vms'); rvm=json.loads(b)['vms'][0]
print('user A vm:', pvm['name'], '| user R vm:', rvm['name'])

print('\n== cross-tenant isolation (foreign resources must 404) ==')
for label, path, m in [
    ('foreign VM detail', f"/vms/{pvm['id']}", 'GET'),
    ('foreign VM metrics', f"/vms/{pvm['id']}/metrics", 'GET'),
    ('foreign VM network', f"/vms/{pvm['id']}/network", 'GET'),
    ('foreign VM backups', f"/vms/{pvm['id']}/backups", 'GET'),
    ('foreign VM snapshots', f"/vms/{pvm['id']}/snapshots", 'GET'),
    ('foreign console mint', f"/vms/{pvm['id']}/console", 'POST'),
    ('foreign power', f"/vms/{pvm['id']}/power", 'POST'),
]:
    st,_ = R(m, path, {} if m=='POST' else None)
    print(f'  {label:22s} -> {st}')

print('\n== staff-only endpoints from a customer account ==')
for path, m in [('/admin/overview','GET'),('/admin/customers','GET'),('/admin/jobs','GET'),
                ('/admin/ipam/pools','GET'),('/admin/billing/summary','GET'),('/vms?scope=all','GET')]:
    st,_ = R(m, path)
    print(f'  {m:4s} {path:26s} -> {st}')

print('\n== CSRF regression (valid session, no token) ==')
st,b = R('POST','/network/requests',{'server_id':rvm['id'],'count':1},csrf=False)
print('  mutation without token ->', st, b[:60])

print('\n== login with a revoked cookie must still work ==')
st,_ = A('POST','/auth/logout'); print('  logout ->', st)
st,_ = A('POST','/auth/login',{'email':EMAIL_A,'password':PW_A},csrf=False)
print('  re-login with dead cookie ->', st, '(200 required)')

print('\n== session revocation ==')
st,b = A('GET','/auth/sessions'); sessions=json.loads(b)['sessions'] if st==200 else []
print('  sessions listed:', len(sessions))
if sessions:
    st,_ = A('POST',f"/auth/sessions/{sessions[0]['id']}/revoke",{})
    print('  revoke one ->', st)
    st,_ = A('GET','/me'); print('  current session still valid ->', st)
