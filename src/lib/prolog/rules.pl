% Blackbox Build rule layer: Datalog rules over AST facts, evaluated by SWI-Prolog.
% Facts (from the editor's Lezer syntax trees):
%   ast_call(File, Line, Callee).          ast_def(File, Kind, Name, Line).
%   ast_import(File, Module).              ast_element(File, Id, Tag, Line).
%   ast_attr(File, Id, Name, Value).       ast_css(File, Line, Property, Value).
% A rule is a clause  violation(File, Line, RuleId, Message) :- Body.
% main/0 prints {"violations": [...]} as JSON.

:- use_module(library(http/json)).
:- use_module(library(lists)).
:- dynamic ast_call/3, ast_def/4, ast_import/2, ast_element/4, ast_attr/4, ast_css/4.
:- discontiguous violation/4.

violation(F, L, "no-document-write", "document.write wipes or blocks the page; build DOM nodes or set textContent instead.") :-
    ast_call(F, L, C),
    memberchk(C, ["document.write", "document.writeln"]).

violation(F, L, "viewport-zoom", "Never block zooming in the viewport meta tag (user-scalable=no or maximum-scale=1); people with low vision rely on it.") :-
    ast_element(F, E, "meta", L),
    ast_attr(F, E, "name", N), string_lower(N, "viewport"),
    ast_attr(F, E, "content", V), string_lower(V, VL),
    split_string(VL, ",", " ", Parts),
    once(( member(P, Parts), memberchk(P, ["user-scalable=no", "user-scalable=0", "maximum-scale=1", "maximum-scale=1.0"]) )).

main :-
    findall(_{file:F, line:L, rule:R, message:M}, violation(F, L, R, M), Vs0),
    sort(Vs0, Vs),
    json_write_dict(current_output, _{violations:Vs}, [width(0)]),
    nl.
