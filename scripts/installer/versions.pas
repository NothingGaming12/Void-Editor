{ Version comparison for void-editor.iss (tested by test-installer.ps1). }

{ Cuts S at the first Sep: returns the part before it, leaves the rest in S.
  Never assign the result to the variable passed as S: Inno's Pascal hands
  the result over by reference, so clearing S would clear it too. }
function NextPart(var S: String; const Sep: String): String;
var
  P: Integer;
begin
  P := Pos(Sep, S);
  if P = 0 then begin
    Result := S;
    S := '';
  end else begin
    Result := Copy(S, 1, P - 1);
    Delete(S, 1, P);
  end;
end;

{ Semantic Versioning's order, which Cargo versions follow: negative when A
  is older than B, 0 when equal, positive when newer. Build metadata (+...)
  doesn't count. }
function CompareVersions(const A, B: String): Integer;
var
  RestA, RestB, PreA, PreB, CoreA, CoreB, PartA, PartB: String;
  NumA, NumB: Integer;
begin
  RestA := A;
  RestB := B;
  PreA := NextPart(RestA, '+');
  PreB := NextPart(RestB, '+');
  CoreA := NextPart(PreA, '-');
  CoreB := NextPart(PreB, '-');
  Result := 0;
  while (Result = 0) and ((CoreA <> '') or (CoreB <> '')) do begin
    PartA := NextPart(CoreA, '.');
    PartB := NextPart(CoreB, '.');
    Result := StrToIntDef(PartA, 0) - StrToIntDef(PartB, 0);
  end;
  if Result <> 0 then
    Exit;
  { 1.0.0-rc.1 comes before 1.0.0 }
  if (PreA = '') or (PreB = '') then begin
    if PreA <> '' then Result := -1;
    if PreB <> '' then Result := 1;
    Exit;
  end;
  while (Result = 0) and ((PreA <> '') or (PreB <> '')) do begin
    PartA := NextPart(PreA, '.');
    PartB := NextPart(PreB, '.');
    NumA := StrToIntDef(PartA, -1);
    NumB := StrToIntDef(PartB, -1);
    if PartA = '' then Result := -1
    else if PartB = '' then Result := 1
    else if (NumA >= 0) and (NumB >= 0) then Result := NumA - NumB
    else if NumA >= 0 then Result := -1
    else if NumB >= 0 then Result := 1
    else Result := CompareStr(PartA, PartB);
  end;
end;
