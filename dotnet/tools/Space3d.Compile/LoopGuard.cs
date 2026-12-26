using Microsoft.CodeAnalysis;
using Microsoft.CodeAnalysis.CSharp;
using Microsoft.CodeAnalysis.CSharp.Syntax;

namespace Space3d.Compile;

/// <summary>
/// Puts a look at the clock into every <c>while</c>, <c>do</c> and <c>for</c>, so that one that never ends stops with
/// its file and line. All of it goes into the line that is there, so the lines of other messages stay right.
/// </summary>
sealed class LoopGuard(string path) : CSharpSyntaxRewriter
{
    public override SyntaxNode? VisitWhileStatement(WhileStatementSyntax node)
    {
        var seen = (WhileStatementSyntax)base.VisitWhileStatement(node)!;
        return seen.WithStatement(Guarded(seen.Statement, node));
    }

    public override SyntaxNode? VisitDoStatement(DoStatementSyntax node)
    {
        var seen = (DoStatementSyntax)base.VisitDoStatement(node)!;
        return seen.WithStatement(Guarded(seen.Statement, node));
    }

    public override SyntaxNode? VisitForStatement(ForStatementSyntax node)
    {
        var seen = (ForStatementSyntax)base.VisitForStatement(node)!;
        return seen.WithStatement(Guarded(seen.Statement, node));
    }

    BlockSyntax Guarded(StatementSyntax body, SyntaxNode loop)
    {
        var line = loop.GetLocation().GetLineSpan().StartLinePosition.Line + 1;
        var guard = SyntaxFactory.ParseStatement(
            $"if(--global::Space3d.Guard.Left<0)global::Space3d.Guard.Check({SymbolDisplay.FormatLiteral(path, true)},{line});");
        return body is BlockSyntax block ? block.WithStatements(block.Statements.Insert(0, guard)) : SyntaxFactory.Block(guard, body);
    }
}
