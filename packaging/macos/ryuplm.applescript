-- With no folder (opened from Finder, whose apps start in /), ask for one;
-- Cancel quits (as ryueda's, #1102).
on run
	try
		open {choose folder with prompt "Choose a ryuplm catalogue folder"}
	end try
end run
on open theItems
	repeat with f in theItems
		do shell script "RYUPLM_APP=" & quoted form of "@BIN@/ryuplm-app" & " " & quoted form of "@BIN@/ryuplm" & " open " & quoted form of POSIX path of f & " > /dev/null 2>&1 &"
	end repeat
end open
