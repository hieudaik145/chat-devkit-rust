using System.Net;
using System.Net.Sockets;
using System.Text;

var port = int.Parse(args[0]);
var listener = new TcpListener(IPAddress.Loopback, port);
listener.Start();
while (true)
{
    using var client = listener.AcceptTcpClient();
    using var stream = client.GetStream();
    var request = new byte[2048];
    _ = stream.Read(request);
    var response = Encoding.ASCII.GetBytes("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
    stream.Write(response);
}

public static class Arithmetic
{
    public static int Add(int left, int right) => left + right;
}
