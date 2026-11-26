# Parser-only structural dump of a PowerShell file as JSON (never executes it). Used by the security contract tests.
param([Parameter(Mandatory)][string]$Path)
$errors = $null
$tokens = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($Path, [ref]$tokens, [ref]$errors)
function Ext($node) { [ordered]@{ line = $node.Extent.StartLineNumber; endLine = $node.Extent.EndLineNumber; text = $node.Extent.Text } }
$all = $ast.FindAll({ $true }, $true)
$top = @()
if ($ast.EndBlock) { $top = @($ast.EndBlock.Statements) }
$dump = [ordered]@{
  errors = @($errors | ForEach-Object { $_.Message })
  params = @($ast.ParamBlock.Parameters | ForEach-Object {
      [ordered]@{
        name = $_.Name.VariablePath.UserPath
        types = @($_.Attributes | Where-Object { $_ -is [System.Management.Automation.Language.TypeConstraintAst] } | ForEach-Object { $_.TypeName.Name })
      }
    })
  functions = @($all | Where-Object { $_ -is [System.Management.Automation.Language.FunctionDefinitionAst] } | ForEach-Object { $_.Name })
  commands = @($all | Where-Object { $_ -is [System.Management.Automation.Language.CommandAst] } | ForEach-Object {
      $c = $_
      $e = Ext $c
      $e.name = $c.GetCommandName()
      $e.parameters = @($c.CommandElements | Where-Object { $_ -is [System.Management.Automation.Language.CommandParameterAst] } | ForEach-Object {
          [ordered]@{ name = $_.ParameterName; argument = $(if ($_.Argument) { $_.Argument.Extent.Text } else { $null }) }
        })
      $e.elements = @($c.CommandElements | ForEach-Object { $_.Extent.Text })
      $e
    })
  binary = @($all | Where-Object { $_ -is [System.Management.Automation.Language.BinaryExpressionAst] } | ForEach-Object {
      $e = Ext $_
      $e.operator = $_.Operator.ToString()
      $e.left = $_.Left.Extent.Text
      $e.right = $_.Right.Extent.Text
      $e
    })
  strings = @($all | Where-Object { $_ -is [System.Management.Automation.Language.StringConstantExpressionAst] -or $_ -is [System.Management.Automation.Language.ExpandableStringExpressionAst] } | ForEach-Object {
      $e = Ext $_
      $e.value = $_.Value
      $e
    })
  ifs = @($all | Where-Object { $_ -is [System.Management.Automation.Language.IfStatementAst] } | ForEach-Object {
      $i = $_
      $e = Ext $i
      $e.condition = $i.Clauses[0].Item1.Extent.Text
      $e.topLevel = [bool]($top | Where-Object { $_ -eq $i })
      $e
    })
  assignments = @($all | Where-Object { $_ -is [System.Management.Automation.Language.AssignmentStatementAst] } | ForEach-Object {
      $e = Ext $_
      $e.left = $_.Left.Extent.Text
      $e.right = $_.Right.Extent.Text
      $e
    })
  exits = @($all | Where-Object { $_ -is [System.Management.Automation.Language.ExitStatementAst] } | ForEach-Object {
      $e = Ext $_
      $e.code = $(if ($_.Pipeline) { $_.Pipeline.Extent.Text } else { $null })
      $e
    })
  throws = @($all | Where-Object { $_ -is [System.Management.Automation.Language.ThrowStatementAst] } | ForEach-Object { Ext $_ })
}
$dump | ConvertTo-Json -Depth 8 -Compress
