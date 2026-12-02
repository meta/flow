import {Agent, Nested, Socket, type ServerOptions} from 'http';
import {Server} from 'net';

declare const options: ServerOptions<>;
new options.request().method() as string;
new options.request().method() as number; // ERROR

new Agent().destroy();
new Agent().missing(); // ERROR

new Nested.message().later() as string; // ERROR

declare const socket: Socket;
socket.write('') as boolean;
socket.end();
socket.on().write('');
socket.missing(); // ERROR

const server = new Server();
server.close();
server.listen(80);
server.listen(''); // ERROR
