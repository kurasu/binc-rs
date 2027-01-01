# Logging in to a server

Status: **accepted and built** 2026-12-22, and tested with the small provider in `fake-provider`.
It works with Authelia, behind nginx, since 2026-12-23. **Keycloak has not been tried yet.**

With only a shared token, everyone who has it can do everything, and nobody is known by name. This is how people log in
with an existing account instead.

- `binc-server` works with any provider for **OpenID Connect**, such as Authelia, Keycloak or a commercial one. It
  stores no passwords and has no user accounts of its own.
- The provider says who somebody is. The server decides if they may come in.
- Everybody who may come in can read and edit everything. Rights for each path can be [added later](#later).
- Login is optional. The shared token, and a server only for this computer, work as they do today.

## How it works

1. The app connects without a token. The server refuses, and its answer says where to log in.
2. The app opens the provider's login page in a browser, and gets an *access token*, usually valid for about an hour,
   and a *refresh token* to get the next one.
3. The app connects again with the access token in `Connect`, in the field that has the shared token today.
4. The server checks the token and the list of allowed people.
5. When the token expires, the server closes the connection. The app gets a new token without asking anyone, and
   connects again. Nothing is lost, because this is the same as any lost connection.

Someone who is removed at the provider, or taken off the list, is therefore out when their current token expires. No
other checks are needed in between.

## Configuring the server

Put this in a file, and start the server with `binc-server <directory> --config <file>`:

```toml
[login]
issuer = "https://auth.example.com"      # the rest of the provider's addresses are found from this
client_id = "binc"                       # the name of the apps at the provider
audience = "https://binc.example.com"    # what tokens for this server are for
groups = ["binc"]                        # who may come in: members of these groups,
users = []                               # and people with these ids
```

- With neither groups nor users the server doesn't start, so that nobody lets in a whole company by accident.
- `users` has the provider's permanent id for a person (`sub`), not a user name. Names can change and be given to
  somebody else, and at some providers people choose them. When the server refuses somebody, it logs their id, which
  can be copied from there.
- The claim that has the groups is called `groups` by default. OpenID Connect doesn't define one, so this can be
  changed with `groups_claim`. The scopes that apps ask for can be changed with `scopes`.
- The shared token can be set as well, for scripts and backups. It gives access to everything that isn't in a folder with [rights](#rights-for-folders).

### Rights for folders

A folder can have a document that says who may read and change what is in it ([SP27](spec-proposals/sp27-rights.md)). People make these themselves, in a program or with `binc rights`. The settings only have this, and all of it can be left out:

```toml
[rights]
default = "write"                        # what everybody may do where no folder says anything: none, read or write
manager_groups = ["admins"]              # members of these groups may do everything everywhere,
manager_users = []                       # and people with these ids
```

**Set at least one manager.** Somebody has to help when the only person who could open a folder has left.

## Configuring the provider

| Setting | Value |
|---|---|
| Client | `binc`, public (without a secret), with PKCE (S256) |
| Ways to log in | Authorization code, device code, refresh token |
| Redirect addresses | `http://127.0.0.1/callback` for programs, and the page of each web app |
| Scopes | `openid`, `profile`, `groups`, `offline_access` |
| Access tokens | Signed (JWT), with the audience from above |

All binc apps can share the client.

| | Authelia | Keycloak |
|---|---|---|
| Signed access tokens | Off by default: set `access_token_signed_response_alg`, for example to `RS256` | Always |
| Audience | List it under `audience`, with `requested_audience_mode: implicit` | A hardcoded audience mapper on the client |
| Groups | In UserInfo, with the scope `groups` | A group mapper. With full paths, the group is called `/binc`. |
| Web apps | Allow the origin of the page under `cors`, for the endpoints `token` and `userinfo` | Set "Web origins" |

The column for Keycloak is from its documentation, and **has not been tried yet.** The one for web apps hasn't either.

### Authelia

With these settings, a program could log in with a browser, get new tokens when it was started again, and open the server:

```yaml
identity_providers:
  oidc:
    lifespans:
      custom:
        binc:
          access_token: '1h'
          refresh_token: '90d'   # by default it is 90 minutes, and then everyone has to log in again after a break
    clients:
      - client_id: 'binc'
        client_name: 'binc'
        client_secret: ''
        public: true
        authorization_policy: 'two_factor'
        require_pkce: true
        pkce_challenge_method: 'S256'
        redirect_uris:
          - 'http://127.0.0.1/callback'   # programs use any port
        audience:
          - 'https://binc.example.com'
        requested_audience_mode: 'implicit'
        scopes: ['openid', 'profile', 'groups', 'offline_access']
        grant_types:
          - 'authorization_code'
          - 'refresh_token'
          - 'urn:ietf:params:oauth:grant-type:device_code'
        response_types: ['code']
        access_token_signed_response_alg: 'RS256'
        token_endpoint_auth_method: 'none'
        lifespan: 'binc'
```

- **"The requested OAuth 2.0 Client does not exist"** means that Authelia hasn't read this: it is in another file, or Authelia was not started again.
- **"… may not use this server"** means that the login works, but the person is in none of the `groups` of the server. Its log has the id of the person, for `users`.
- The names of people are not in its tokens, so both the server and the apps ask UserInfo. For web apps, `cors` therefore needs the `userinfo` endpoint as well.

### nginx

The site needs a certificate for its own name. Authelia must not protect it, because apps can't get past a login page:

```nginx
server {
    listen 443 ssl;
    server_name binc.example.com;
    ssl_certificate     /etc/letsencrypt/live/binc.example.com/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/binc.example.com/privkey.pem;

    location = /binc {
        proxy_pass http://127.0.0.1:2525;
        proxy_http_version 1.1;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_set_header Host $host;
        # The server sends a ping every 30 seconds
        proxy_read_timeout 120s;
        proxy_send_timeout 120s;
    }

    location / { return 404; }
}
```

### Without a provider

To try the login, run a fake provider. It lets everyone log in as anybody, without a password, and prints a
configuration for the server:

```bash
cargo run -p fake-provider -- 127.0.0.1:9000
```

## Checking a token

The server fetches the provider's keys when it starts, and again if a token has an unknown key, but at most once a
minute. A token is accepted if all of this is true:

- It is signed with one of these keys, by an algorithm with a public key. `none` and shared secrets are refused.
- The issuer is the configured one, and it has not expired. The clocks may differ by a minute.
- The audience contains the configured one. This keeps out tokens for the user's other apps, which have the same
  issuer. It must not be the client id, because then an ID token would pass too, and those are not meant for servers.
- It has one of the allowed groups or ids.

If the name or the groups are not in the token, the server asks the provider's UserInfo endpoint, and checks that the
answer is about the same person. That happens for each connection.

Tokens that aren't signed can only be checked by asking the provider with a secret of the server (introspection).
That is left out at first. Both providers above can sign them.

## The protocol

The live sync protocol needs no new version. The changes are:

- **Error 2 (wrong token) can say where to log in:** issuer, client id, scopes and audience, after the known fields.
  Older clients ignore them. This also works over TCP, where there is no HTTP to ask.
- **Error 11, not allowed:** the token is valid, but the person may not come in. Logging in again won't help, so the
  app says that instead of asking again.
- **Error 12, try again later:** the provider can't be reached. The app keeps trying.

Older clients don't know 11 and 12, and will keep trying to connect.

The names of people are then checked:

- **A name belongs to the first person who came with it** ([SP27](spec-proposals/sp27-rights.md#first-who-is-who)). Somebody else with the same one becomes "Ann Berg (2)". The server keeps them in `.binc-server.people`, so include that file in backups.
- **Presence** shows that name, whatever the client sent.
- **The author** of a transaction is set by the server when it stores it. The history of a file that is uploaded stays
  as it is.

## Where it is in the code

| Where | What |
|---|---|
| `binc-protocol` | The engine still does no I/O. For `Connect` it returns an action "check this token", and goes on when it hears the answer. The simulator can then test late answers and expired tokens. |
| `binc-server` | Reading the configuration, checking tokens, and closing connections when tokens expire. |
| `binc-login` | Getting, storing and refreshing tokens, for programs and web pages. Tests put the logins in a folder with `BINC_LOGIN_DIR`. |
| `binc-repo` | A hook that is asked for a token, and an event when somebody has to log in. It knows nothing of OpenID Connect, so an application can also get tokens in its own way. |
| Explorer, web client | "Log in" and "Log out", instead of only a field for the token. |
| `binc` command | `binc login <address>` and `binc logout <address>`. |

Two more things follow from this:

- **A session belongs to a person.** A new connection replaces the older one with the same session. With logins, that
  is only allowed if both are the same person. Otherwise the new one is refused with error 12, until the older one is
  gone.
- **Changes that were not sent belong to a person too.** If somebody else logs in on the same computer, they are not
  sent under the new name. The document can't be opened from the server until the first person has logged in again and
  they are sent. Changes that were made with the shared token belong to nobody, and go to the next person.

## Logging in from each kind of app

- **Programs with a window, and the command line:** the program opens the browser, and gets the answer on a temporary
  port of this computer.
- **The command line on another computer,** without a browser: it shows a code, which is entered on any device. Not all
  providers support this.
- **Web apps:** the login opens in a second window, because leaving the page would lose changes that were not sent. The
  tokens are only kept in memory. After loading the page again, one click is enough while the provider remembers the
  user.

Programs keep the refresh token in a file that only the user can read, so that nobody has to log in every hour. It is encrypted
with a key in the system's password store, or not encrypted if there is none. The key never changes: macOS asks for permission
in a window of its own when another program wants to read something there, also when a program was built again, and twice more
when it wants to change it. Before 2026-12-23, the refresh token itself was there, which meant three questions, again every hour. Several programs can share a login, so only one at a time may
refresh it: many providers replace the refresh token each time, and end the login if an old one is used.

## What can go wrong

- **A malicious server** could name your provider and the audience of your real server, and so get a token for it. The
  apps therefore ask before each login: "binc.other.example wants you to log in at auth.example.com". They never send a
  token to another server than the one it was made for. This depends on the user reading the question.
- **Tokens could be read on the way.** Apps only send them over `bincs://`, or to this computer. The server needs a
  proxy with HTTPS in front of it for that, as it does today.
- **The proxy must let `/binc` through** without its own login page, or the apps can't connect. The server checks
  everyone who connects itself.
- **The provider is down:** those who are connected can go on until their token expires, and edit without a connection
  after that.

## Still to do

1. Try it with Keycloak, and with Authelia from a web page and with a code on another device, and write down the settings that work.
2. Try the password stores of Windows and Linux.

## Decisions

All accepted 2026-12-22:

1. **OpenID Connect with signed access tokens,** and no other kind at first.
2. **Everybody who may come in can do everything,** at first.
3. **The changes to the protocol:** login details in error 2, and the errors 11 and 12.
4. **The server sets the author of transactions,** because otherwise the history can claim that somebody else made a
   change. It means that an app can't write another author, such as "Import", for a logged-in user.

## Later

- **Rights for each path:** the same file can get rules such as "group `family` may read `recipes/`". That needs
  documents that can be opened but not edited, and lists without what somebody can't read. Nothing above has to change
  for it.
- **Separate tokens for scripts,** each with its own name and rights.
- **Introspection,** for providers that can't sign access tokens.

## Sources

- Authelia: [clients](https://www.authelia.com/configuration/identity-providers/openid-connect/clients/),
  [provider](https://www.authelia.com/configuration/identity-providers/openid-connect/provider/),
  [supported standards](https://www.authelia.com/integration/openid-connect/introduction/),
  [claims](https://www.authelia.com/integration/openid-connect/openid-connect-1.0-claims/)
- Keycloak: [server administration](https://www.keycloak.org/docs/latest/server_admin/index.html)
- Signed access tokens: [RFC 9068](https://www.rfc-editor.org/rfc/rfc9068). It also wants the type `at+jwt` in a token.
  The server doesn't insist on that, in case a provider leaves it out. The check of the audience is what keeps ID
  tokens out.
