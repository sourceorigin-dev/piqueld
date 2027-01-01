import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { once } from "node:events";
import { readFileSync, writeFileSync } from "node:fs";
import { request, type IncomingMessage, type RequestListener } from "node:http";
import { createServer } from "node:https";
import { join } from "node:path";
import type { Duplex } from "node:stream";
import { getCACertificates, setDefaultCACertificates } from "node:tls";

/** Trust each disposable CA only in this test process, until its last connection closes. */
const roots = getCACertificates();
const trusted = new Set<string>();

function certificates(directory: string) {
  const run = (args: string) =>
    execFileSync("openssl", args.split(" "), { cwd: directory, stdio: "pipe" });
  writeFileSync(
    join(directory, "tls.cnf"),
    `[req]
distinguished_name=subject
[subject]
[root]
basicConstraints=critical,CA:TRUE,pathlen:0
keyUsage=critical,keyCertSign,cRLSign
[server]
basicConstraints=critical,CA:FALSE
keyUsage=critical,digitalSignature,keyEncipherment
extendedKeyUsage=serverAuth
subjectAltName=DNS:localhost,IP:127.0.0.1
`,
  );
  const req = "req -config tls.cnf -newkey rsa:2048 -nodes -sha256";
  run(`${req} -x509 -days 1 -subj /CN=piqueld-fixture -extensions root -keyout ca.key -out ca.pem`);
  run(`${req} -new -subj /CN=localhost -keyout server.key -out server.csr`);
  run(
    "x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial " +
      "-out server.pem -days 1 -sha256 -extfile tls.cnf -extensions server",
  );
  return {
    key: readFileSync(join(directory, "server.key")),
    cert: readFileSync(join(directory, "server.pem")),
  };
}

/** A loopback TLS listener that can lose a reply after the daemon has processed a request. */
export class Https {
  readonly #server = createServer();
  readonly #sockets = new Set<Duplex>();
  #root = "";
  #offline = true;
  #drop: string | undefined;
  #streams = 0;
  #terminals = 0;
  protected upstream = 0;
  onDashboardAuth?: RequestListener;
  onDashboardSettings?: RequestListener;

  get activeStreams() {
    return this.#streams;
  }

  get activeTerminals() {
    return this.#terminals;
  }

  get port() {
    const address = this.#server.address();
    assert.ok(address !== null && typeof address !== "string");
    return address.port;
  }

  get origin() {
    return `https://localhost:${String(this.port)}`;
  }

  protected async listen(directory: string) {
    this.#server.setSecureContext(certificates(directory));
    this.#root = readFileSync(join(directory, "ca.pem"), "utf8");
    trusted.add(this.#root);
    setDefaultCACertificates([...roots, ...trusted]);
    this.#server.on("connection", (socket) => {
      if (this.#offline) {
        socket.destroy();
        return;
      }
      this.#sockets.add(socket);
      socket.once("close", () => this.#sockets.delete(socket));
    });
    this.#server.on("request", (req, res) => {
      const path = req.url?.split("?")[0];
      if (path === "/dashboard/auth" && this.onDashboardAuth !== undefined) {
        this.onDashboardAuth(req, res);
        return;
      }
      if (path === "/dashboard/settings" && this.onDashboardSettings !== undefined) {
        this.onDashboardSettings(req, res);
        return;
      }
      const drop = this.#drop === `${String(req.method)} ${String(path)}`;
      if (drop) this.#drop = undefined;
      const upstream = this.#forward(req);
      upstream.on("error", () => res.destroy());
      res.once("close", () => upstream.destroy());
      upstream.on("response", (reply) => {
        reply.on("error", () => res.destroy());
        if (drop) {
          reply.once("end", () => res.destroy());
          reply.resume();
          return;
        }
        if (reply.headers["content-type"]?.startsWith("text/event-stream") === true) {
          this.#streams++;
          res.once("close", () => this.#streams--);
        }
        res.writeHead(reply.statusCode ?? 502, reply.headers);
        res.flushHeaders();
        reply.pipe(res);
      });
      req.pipe(upstream);
    });
    this.#server.on("upgrade", (req, socket, head) => {
      const upstream = this.#forward(req);
      upstream.on("error", () => socket.destroy());
      upstream.on("response", (reply) => {
        reply.resume();
        socket.end(`HTTP/1.1 ${String(reply.statusCode)} Refused\r\n\r\n`);
      });
      upstream.on("upgrade", (reply, remote, rest) => {
        this.#terminals++;
        remote.on("error", () => socket.destroy());
        remote.once("close", () => socket.destroy());
        socket.on("error", () => remote.destroy());
        socket.once("close", () => {
          this.#terminals--;
          remote.destroy();
        });
        socket.write("HTTP/1.1 101 Switching Protocols\r\n");
        for (const [key, value] of Object.entries(reply.headers))
          socket.write(`${key}: ${String(value)}\r\n`);
        socket.write("\r\n");
        socket.write(rest);
        remote.write(head);
        remote.pipe(socket).pipe(remote);
      });
      upstream.end();
    });
    this.#server.listen(0, "127.0.0.1");
    await once(this.#server, "listening");
  }

  #forward(req: IncomingMessage) {
    return request({
      host: "127.0.0.1",
      port: this.upstream,
      method: req.method,
      path: req.url,
      headers: req.headers,
      agent: false,
    });
  }

  dropResponse(method: string, path: string) {
    this.#drop = `${method} ${path}`;
  }

  disconnect() {
    this.#offline = true;
    for (const socket of this.#sockets) socket.destroy();
  }

  connect() {
    this.#offline = false;
  }

  protected async shutdown() {
    this.disconnect();
    if (this.#server.listening)
      await new Promise<void>((done) =>
        this.#server.close(() => {
          done();
        }),
      );
    if (trusted.delete(this.#root)) setDefaultCACertificates([...roots, ...trusted]);
  }
}
