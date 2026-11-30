on run argv
    set packagePath to quoted form of (item 1 of argv)
    try
        do shell script ("/usr/sbin/installer -pkg " & packagePath & " -target /") with administrator privileges
    on error errorMessage number errorNumber
        if errorNumber is not -128 then error errorMessage number errorNumber
    end try
end run
