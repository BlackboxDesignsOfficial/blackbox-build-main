% Blackbox Build planner (SWI-Prolog). Consulted together with a facts file:
%   task_term(Term).                                 words of the task
%   hit(Rank, File, Name, Kind, Line, End).           candidates (rank 1 = best; words, meaning and call graph fused)
%   calls(CallerFile, CallerName, CalleeName, Line).  call-graph edges around the candidates
%   defines(File, Name, Line).                        where each candidate name is defined
%   solved_file(File). failed_file(File).             files a similar solved / failed task changed (memory)
%   lexical(File, Name).                              the index matched the symbol by words
%   request_part(Id, Text).                           the request (0) and its parts (1, 2, ...)
%   grounds(Id, File, Name, Line, End, Strength).     the embedding model links part Id to the symbol (50-100)
% main/0 prints one JSON object: ordered steps, callers to re-check, duplicate risks,
% and how each part of the request maps onto the code.

:- use_module(library(http/json)).
:- use_module(library(lists)).
:- use_module(library(apply)).
:- use_module(library(pairs)).
:- use_module(library(aggregate)).
:- dynamic task_term/1, hit/6, calls/4, defines/3, solved_file/1, failed_file/1.
:- dynamic lexical/2, request_part/2, grounds/6.
:- discontiguous step_json/2.

% Meant: the embedding model links the request, or one of its parts, to the symbol.
meant(File, Name) :- grounds(_, File, Name, _, _, _), !.

% A target is a top-3 candidate, one whose name shares a word with the task,
% or one the request means.
target(Rank, File, Name, Line, End) :-
    hit(Rank, File, Name, _Kind, Line, End),
    ( Rank =< 3 -> true ; name_matches_task(Name) -> true ; meant(File, Name) ).

name_matches_task(Name) :-
    string_lower(Name, Lower),
    task_term(T), string_lower(T, TL),
    sub_string(Lower, _, _, _, TL), !.

% How a target was found: by words, by meaning, or both.
via(File, Name, Via) :-
    (   lexical(File, Name), meant(File, Name) -> Via = "words+meaning"
    ;   meant(File, Name) -> Via = "meaning"
    ;   lexical(File, Name) -> Via = "words"
    ;   Via = "rank"
    ).

% The strongest link the embedding model makes to a symbol (0 without one).
strength(File, Name, S) :-
    ( aggregate_all(max(X), grounds(_, File, Name, _, _, X), Max) -> S = Max ; S = 0 ).

% Each part of the request is covered by the symbol it means most ...
covered(Id, Text, File, Name, Line, S) :-
    request_part(Id, Text), Id > 0,
    aggregate_all(max(X, F-N-L), grounds(Id, F, N, L, _, X), max(S, File-Name-Line)).

% ... or nothing in the code stands out for it: likely new code to write.
uncovered(Id, Text) :-
    request_part(Id, Text), Id > 0,
    \+ grounds(Id, _, _, _, _, _).

% Graph expansion: callers of a target that are not targets themselves must be re-checked.
impacted(CallerFile, CallerName, Line, Callee) :-
    target(_, _, Callee, _, _),
    calls(CallerFile, CallerName, Callee, Line),
    \+ target(_, CallerFile, CallerName, _, _).

% Order: definitions first (best rank first), then a caller only after what it calls.
% Memory facts: a file a similar solved task changed moves up.
rank_key(Rank, File, Key) :- ( solved_file(File) -> Key is Rank - 1.5 ; Key = Rank ).

ordered_targets(Targets) :-
    findall(Key-t(File, Name, Line, End), (target(Rank, File, Name, Line, End), rank_key(Rank, File, Key)), Pairs),
    keysort(Pairs, Sorted),
    pairs_values(Sorted, Ts),
    list_to_set(Ts, Targets).

% A name defined in more than one file: a second definition is a likely duplicate.
duplicate(Name, Files) :-
    setof(N, F^L^defines(F, N, L), Names),
    member(Name, Names),
    setof(F, L^defines(F, Name, L), Files),
    Files = [_, _ | _].

step_json(t(File, Name, Line, End), _{action:"edit", file:File, name:Name, line:Line, end:End, via:Via, sim:S}) :-
    via(File, Name, Via),
    strength(File, Name, S).
caller_json(c(File, Name, Line, Callee), _{file:File, name:Name, line:Line, callee:Callee}).
dup_json(Name-Files, _{name:Name, files:Files}).
part_json(p(Id, Text, File, Name, Line, S), _{part:Id, text:Text, file:File, name:Name, line:Line, sim:S}).
gap_json(Id-Text, _{part:Id, text:Text}).

main :-
    ordered_targets(Targets),
    findall(c(F, N, L, C), impacted(F, N, L, C), C0), sort(C0, Callers),
    findall(N-Fs, duplicate(N, Fs), Dups),
    findall(F, (solved_file(F), target(_, F, _, _, _)), P0), sort(P0, Prior),
    findall(F, (failed_file(F), target(_, F, _, _, _)), A0), sort(A0, Avoid),
    findall(p(Id, T, F, N, L, S), covered(Id, T, F, N, L, S), G0), sort(G0, Grounded),
    findall(Id-T, uncovered(Id, T), U0), sort(U0, Uncovered),
    maplist(step_json, Targets, Steps),
    maplist(caller_json, Callers, CallersJ),
    maplist(dup_json, Dups, DupsJ),
    maplist(part_json, Grounded, GroundedJ),
    maplist(gap_json, Uncovered, UncoveredJ),
    json_write_dict(current_output,
        _{steps:Steps, callers:CallersJ, duplicates:DupsJ, prior:Prior, avoid:Avoid, grounded:GroundedJ, uncovered:UncoveredJ},
        [width(0)]),
    nl.
