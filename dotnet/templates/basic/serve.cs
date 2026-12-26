// dotnet run --file serve.cs: shows the page that `dotnet build` made at http://localhost:4790/
#:property PublishAot=false
using System.Net;

var page = Path.GetFullPath("bin/page");
using var listener = new HttpListener();
listener.Prefixes.Add("http://localhost:4790/");
listener.Start();
Console.WriteLine("Play at http://localhost:4790/ - stop with Ctrl+C");
while (true)
{
    var context = await listener.GetContextAsync();
    using var answer = context.Response;
    var file = Path.GetFullPath(Path.Join(page, context.Request.Url!.LocalPath));
    if (file == page || file == page + Path.DirectorySeparatorChar) file = Path.Combine(page, "index.html");
    if (!file.StartsWith(page + Path.DirectorySeparatorChar) || !File.Exists(file))
    {
        answer.StatusCode = 404;
        continue;
    }
    answer.ContentType = Path.GetExtension(file) switch
    {
        ".html" => "text/html", ".js" => "text/javascript", ".json" => "application/json", ".wasm" => "application/wasm", _ => "application/octet-stream",
    };
    answer.AddHeader("Cache-Control", "no-cache");
    try { await answer.OutputStream.WriteAsync(File.ReadAllBytes(file)); }
    catch (HttpListenerException) { } // the browser went away
}
